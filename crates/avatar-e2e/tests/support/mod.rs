//! Shared server, browser, and JavaScript coverage helpers for the Rust e2e suite.

use anyhow::{Context, Result, anyhow, bail};
use chromiumoxide::browser::{Browser, BrowserConfig};
use chromiumoxide::cdp::browser_protocol::fetch::{
    ContinueRequestParams, EventRequestPaused, FailRequestParams,
};
use chromiumoxide::cdp::browser_protocol::network::{
    BlockPattern, EnableParams as NetworkEnableParams, ErrorReason, ResourceType,
    SetBlockedUrLsParams,
};
use chromiumoxide::cdp::js_protocol::profiler::ScriptCoverage;
use chromiumoxide::cdp::js_protocol::profiler::{
    EnableParams as ProfilerEnableParams, StartPreciseCoverageParams, TakePreciseCoverageParams,
};
use chromiumoxide::page::Page;
use futures_util::StreamExt;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::process::{Child, Command};
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep};

const TARGETS: [(&str, &str); 2] = [
    ("/static/app.js", "static/app.js"),
    ("/static/hydrate.js", "static/hydrate.js"),
];

const HELPERS_JS: &str = r#"
(() => {
  const e2e = {
    q(selector) { return document.querySelector(selector); },
    qa(selector) { return Array.from(document.querySelectorAll(selector)); },
    click(selector) {
      const element = this.q(selector);
      if (!element) throw new Error("missing element: " + selector);
      element.click();
      return true;
    },
    fill(selector, value) {
      const element = this.q(selector);
      if (!element) throw new Error("missing element: " + selector);
      element.focus();
      element.value = value;
      element.dispatchEvent(new Event("input", { bubbles: true }));
      element.dispatchEvent(new Event("change", { bubbles: true }));
      return true;
    },
    select(selector, value) {
      const element = this.q(selector);
      if (!element) throw new Error("missing element: " + selector);
      element.value = value;
      element.dispatchEvent(new Event("change", { bubbles: true }));
      return true;
    },
    text(selector) {
      const element = this.q(selector);
      return element ? element.textContent : null;
    },
    attr(selector, name) {
      const element = this.q(selector);
      return element ? element.getAttribute(name) : null;
    },
    value(selector) {
      const element = this.q(selector);
      return element ? element.value : null;
    },
    count(selector) { return this.qa(selector).length; },
    hasClass(selector, name) {
      const element = this.q(selector);
      return Boolean(element && element.classList.contains(name));
    },
    visible(selector) {
      const element = this.q(selector);
      if (!element) return false;
      const rect = element.getBoundingClientRect();
      return rect.width > 0 && rect.height > 0;
    },
    focused(selector) {
      const element = this.q(selector);
      return Boolean(element && document.activeElement === element);
    },
    setConfirm(value) { window.confirm = () => value; },
    realFetch() {
      if (!window.__e2eRealFetch) {
        window.__e2eRealFetch = window.fetch.bind(window);
      }
      return window.__e2eRealFetch;
    },
    mockGenerate() {
      const real = this.realFetch();
      window.fetch = async (input, init) => {
        const url = typeof input === "string" ? input : input.url;
        if (url === "/generate" && window.__generateStatus) {
          if (window.__generateDelay) {
            await new Promise((resolve) => setTimeout(resolve, window.__generateDelay));
          }
          return new Response("failed", { status: window.__generateStatus });
        }
        return real(input, init);
      };
    },
    mockDelete() {
      const real = this.realFetch();
      window.fetch = async (input, init) => {
        const url = typeof input === "string" ? input : input.url;
        if (url.startsWith("/avatar/") && window.__deleteMode === "fail") {
          return new Response("failed", { status: 500 });
        }
        return real(input, init);
      };
    },
    mockClear() {
      const real = this.realFetch();
      window.fetch = async (input, init) => {
        const url = typeof input === "string" ? input : input.url;
        if (url === "/clear-all" && window.__clearMode === "fail") {
          return new Response("failed", { status: 500 });
        }
        return real(input, init);
      };
    },
    mockArchive() {
      const real = this.realFetch();
      window.fetch = async (input, init) => {
        const url = typeof input === "string" ? input : input.url;
        if (url !== "/download-all") return real(input, init);
        const mode = window.__archiveMode || "pass";
        if (mode === "pass") return real(input, init);
        if (mode === "404") {
          return new Response(JSON.stringify({ error: "no avatars in this session" }), {
            status: 404,
            headers: { "content-type": "application/json" },
          });
        }
        if (mode === "429") return new Response(JSON.stringify({ error: "slow" }), { status: 429 });
        if (mode === "429-retry") {
          return new Response(JSON.stringify({ error: "slow" }), {
            status: 429,
            headers: { "content-type": "application/json", "retry-after": "30" },
          });
        }
        if (mode === "503-json") {
          return new Response(JSON.stringify({ code: "archive_over_cap", cap: 25 }), {
            status: 503,
            headers: { "content-type": "application/json" },
          });
        }
        if (mode === "503-bad-json") return new Response("not json", { status: 503 });
        return new Response("failed", { status: 500 });
      };
    },
    captureDownloads() {
      window.__downloads = [];
      HTMLAnchorElement.prototype.click = function () {
        window.__downloads.push({ download: this.download, href: this.href });
      };
    },
  };
  window.__e2e = e2e;
})();
"#;

/// Path to the repository root containing the shared `static/` assets.
pub fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .find(|path| path.join("static/app.js").is_file())
        .expect("repository root with static/app.js")
        .to_path_buf()
}

/// JSON string literal safe to embed in evaluated JavaScript.
pub fn js_str(value: &str) -> String {
    serde_json::to_string(value).expect("JSON string encoding")
}

/// Real Axum binary plus a mock RoboHash upstream, both stopped on drop.
pub struct TestServer {
    /// Base URL of the running app.
    pub base_url: String,
    child: Child,
    upstream: JoinHandle<()>,
}

impl TestServer {
    /// Build the app binary and Leptos bundle first, then start the app.
    pub async fn start() -> Result<Self> {
        let root = workspace_root();
        let app_bin = std::env::var("E2E_APP_BIN")
            .map(PathBuf::from)
            .unwrap_or_else(|_| root.join("target/debug/avatar-generator"));
        if !app_bin.exists() {
            bail!(
                "E2E app binary not found: {}. Run `cargo build -p avatar-generator` first.",
                app_bin.display()
            );
        }
        let site_root = std::env::var("E2E_LEPTOS_SITE_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|_| root.join("target/site"));
        let png = std::fs::read(root.join("static/favicon-32.png"))
            .context("read mock upstream PNG")
            .expect("e2e step");
        let upstream_listener = TcpListener::bind("127.0.0.1:0")
            .await
            .context("bind mock upstream")
            .expect("e2e step");
        let upstream_addr = upstream_listener.local_addr().expect("e2e step");
        let upstream = tokio::spawn(serve_mock_upstream(upstream_listener, png));
        let port = free_port().await.expect("e2e step");
        let mut command = Command::new(&app_bin);
        command
            .env("PORT", port.to_string())
            .env("STATIC_DIR", root.join("static"))
            .env("LEPTOS_SITE_ROOT", &site_root)
            .env("ROBOHASH_BASE_URL", format!("http://{upstream_addr}"))
            .env("RUST_LOG", "error")
            .env("TRUSTED_PROXY_CIDRS", "")
            .stdout(Stdio::null())
            .stderr(Stdio::inherit());
        let mut child = command
            .spawn()
            .context("spawn avatar-generator")
            .expect("e2e step");
        let base_url = format!("http://127.0.0.1:{port}");
        wait_for_health(&base_url, &mut child)
            .await
            .expect("e2e step");
        Ok(Self {
            base_url,
            child,
            upstream,
        })
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
        self.upstream.abort();
    }
}

async fn free_port() -> Result<u16> {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("e2e step");
    Ok(listener.local_addr()?.port())
}

async fn serve_mock_upstream(listener: TcpListener, png: Vec<u8>) {
    loop {
        let Ok((mut socket, _)) = listener.accept().await else {
            break;
        };
        let png = png.clone();
        tokio::spawn(async move {
            let mut request = Vec::new();
            let mut buffer = [0u8; 2048];
            loop {
                match socket.read(&mut buffer).await {
                    Ok(0) | Err(_) => break,
                    Ok(read) => {
                        request.extend_from_slice(&buffer[..read]);
                        if request.windows(4).any(|window| window == b"\r\n\r\n") {
                            break;
                        }
                    }
                }
            }
            let header = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: image/png\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                png.len()
            );
            let _ = socket.write_all(header.as_bytes()).await;
            let _ = socket.write_all(&png).await;
            let _ = socket.shutdown().await;
        });
    }
}

async fn wait_for_health(base_url: &str, child: &mut Child) -> Result<()> {
    let client = reqwest::Client::new();
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(status) = child.try_wait()? {
            bail!("avatar-generator exited before becoming ready: {status}");
        }
        if let Ok(response) = client.get(format!("{base_url}/healthz")).send().await
            && response.status().is_success()
        {
            return Ok(());
        }
        if Instant::now() >= deadline {
            bail!("avatar-generator did not become ready at {base_url}");
        }
        sleep(Duration::from_millis(100)).await;
    }
}

/// Browser process with a temporary profile.
pub struct BrowserHarness {
    /// Chromium CDP browser handle.
    pub browser: Browser,
    handler: JoinHandle<()>,
    _profile: TempDir,
}

impl BrowserHarness {
    /// Launch headless Chromium using `E2E_CHROME` or a system binary.
    pub async fn launch() -> Result<Self> {
        let executable = find_browser().expect("e2e step");
        let profile = tempfile::tempdir()
            .context("create browser profile")
            .expect("e2e step");
        let config = BrowserConfig::builder()
            .chrome_executable(&executable)
            .no_sandbox()
            .new_headless_mode()
            .enable_request_intercept()
            .user_data_dir(profile.path())
            .window_size(1280, 900)
            .arg("--disable-dev-shm-usage")
            .build()
            .map_err(|error| anyhow!(error))
            .expect("e2e step");
        let (browser, mut handler) = Browser::launch(config)
            .await
            .with_context(|| format!("launch browser at {}", executable.display()))
            .expect("e2e step");
        let handler = tokio::spawn(async move {
            while let Some(event) = handler.next().await {
                if event.is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            browser,
            handler,
            _profile: profile,
        })
    }

    /// Close the browser and its handler task.
    pub async fn close(self) -> Result<()> {
        let mut browser = self.browser;
        browser
            .close()
            .await
            .context("close browser")
            .expect("e2e step");
        let _ = self.handler.await;
        Ok(())
    }
}

fn find_browser() -> Result<PathBuf> {
    for key in ["E2E_CHROME", "PLAYWRIGHT_CHROMIUM_EXECUTABLE"] {
        if let Ok(path) = std::env::var(key) {
            let path = PathBuf::from(path);
            if path.is_file() {
                return Ok(path);
            }
            bail!("{key} points to a missing browser: {}", path.display());
        }
    }
    let names = [
        "chromium",
        "chromium-browser",
        "google-chrome",
        "google-chrome-stable",
    ];
    if let Some(path) = std::env::var_os("PATH") {
        for directory in std::env::split_paths(&path) {
            for name in names {
                let candidate = directory.join(name);
                if candidate.is_file() {
                    return Ok(candidate);
                }
            }
        }
    }
    for candidate in [
        "/usr/bin/chromium",
        "/usr/bin/chromium-browser",
        "/usr/bin/google-chrome",
        "/usr/bin/google-chrome-stable",
        "/opt/google/chrome/google-chrome",
    ] {
        let path = PathBuf::from(candidate);
        if path.is_file() {
            return Ok(path);
        }
    }
    bail!("Chromium not found; set E2E_CHROME to a Chromium or Chrome binary")
}

/// One browser page with JavaScript coverage collection.
pub struct PageSession {
    /// CDP page handle.
    pub page: Page,
    block_navigation: Arc<AtomicBool>,
    navigation_blocked: Arc<AtomicBool>,
    request_task: JoinHandle<()>,
}

impl PageSession {
    /// Navigate to `url` and wait for the document to finish loading.
    pub async fn goto(&self, url: &str) -> Result<()> {
        self.page
            .goto(url)
            .await
            .with_context(|| format!("navigate to {url}"))
            .expect("e2e step");
        wait_ready(&self.page).await
    }

    /// Reload the current document and wait for it to finish loading.
    pub async fn reload(&self) -> Result<()> {
        self.page
            .reload()
            .await
            .context("reload page")
            .expect("e2e step");
        wait_ready(&self.page).await
    }

    /// Fail the next document navigation so the current page stays alive.
    pub fn block_navigation(&self) {
        self.navigation_blocked.store(false, Ordering::SeqCst);
        self.block_navigation.store(true, Ordering::SeqCst);
    }

    /// Wait until the blocked navigation attempt was aborted.
    pub async fn wait_navigation_blocked(&self, timeout: Duration) -> Result<()> {
        let deadline = Instant::now() + timeout;
        while !self.navigation_blocked.load(Ordering::SeqCst) {
            if Instant::now() >= deadline {
                bail!("timed out waiting for blocked navigation");
            }
            sleep(Duration::from_millis(25)).await;
        }
        Ok(())
    }

    /// Allow document navigation again.
    pub fn release_navigation(&self) {
        self.block_navigation.store(false, Ordering::SeqCst);
    }

    /// Take V8 coverage now without closing the page.
    pub async fn capture(&self, collector: &mut CoverageCollector) -> Result<()> {
        let coverage = self
            .page
            .execute(TakePreciseCoverageParams::default())
            .await
            .context("take V8 coverage")
            .expect("e2e step");
        collector.record(&coverage.result.result)
    }

    /// Take final V8 coverage from this page, merge it, and close the page.
    pub async fn finish(self, collector: &mut CoverageCollector) -> Result<()> {
        self.request_task.abort();
        self.capture(collector).await.expect("e2e step");
        self.page
            .close()
            .await
            .context("close page")
            .expect("e2e step");
        Ok(())
    }
}

/// Open an isolated page, optionally blocking URLs and adding init scripts.
pub async fn open_page(
    browser: &Browser,
    base_url: &str,
    blocked_urls: &[&str],
    init_scripts: &[&str],
) -> Result<PageSession> {
    browser
        .clear_cookies()
        .await
        .context("clear cookies")
        .expect("e2e step");
    let page = browser
        .new_page("about:blank")
        .await
        .context("new page")
        .expect("e2e step");
    page.add_init_script(HELPERS_JS)
        .await
        .context("install JS helpers")
        .expect("e2e step");
    for script in init_scripts {
        page.add_init_script(*script)
            .await
            .context("install page init script")
            .expect("e2e step");
    }
    if !blocked_urls.is_empty() {
        page.execute(NetworkEnableParams::default())
            .await
            .context("enable network domain")
            .expect("e2e step");
        let patterns: Vec<BlockPattern> = blocked_urls
            .iter()
            .map(|pattern| BlockPattern::new(*pattern, true))
            .collect();
        page.execute(
            SetBlockedUrLsParams::builder()
                .url_patterns(patterns)
                .build(),
        )
        .await
        .context("block page URLs")
        .expect("e2e step");
    }
    page.execute(ProfilerEnableParams::default())
        .await
        .context("enable profiler")
        .expect("e2e step");
    page.execute(
        StartPreciseCoverageParams::builder()
            .call_count(true)
            .detailed(true)
            .build(),
    )
    .await
    .context("start precise coverage")
    .expect("e2e step");
    let block_navigation = Arc::new(AtomicBool::new(false));
    let navigation_blocked = Arc::new(AtomicBool::new(false));
    let mut events = page
        .event_listener::<EventRequestPaused>()
        .await
        .context("listen for request pauses")
        .expect("e2e step");
    let listener_page = page.clone();
    let listener_block = Arc::clone(&block_navigation);
    let listener_blocked = Arc::clone(&navigation_blocked);
    let request_task = tokio::spawn(async move {
        while let Some(event) = events.next().await {
            if event.resource_type == ResourceType::Document
                && listener_block.load(Ordering::SeqCst)
            {
                let _ = listener_page
                    .execute(FailRequestParams::new(
                        event.request_id.clone(),
                        ErrorReason::Aborted,
                    ))
                    .await;
                listener_blocked.store(true, Ordering::SeqCst);
            } else {
                let _ = listener_page
                    .execute(ContinueRequestParams::new(event.request_id.clone()))
                    .await;
            }
        }
    });
    let session = PageSession {
        page,
        block_navigation,
        navigation_blocked,
        request_task,
    };
    session.goto(base_url).await.expect("e2e step");
    Ok(session)
}

async fn wait_ready(page: &Page) -> Result<()> {
    wait_for(
        page,
        "document.readyState === 'complete'",
        Duration::from_secs(15),
        "document ready",
    )
    .await
}

/// Poll a JavaScript boolean expression until it is true.
pub async fn wait_for(page: &Page, expression: &str, timeout: Duration, label: &str) -> Result<()> {
    let deadline = Instant::now() + timeout;
    let mut last_error = None;
    loop {
        match page.evaluate(expression).await {
            Ok(result) if result.value() == Some(&Value::Bool(true)) => return Ok(()),
            Ok(_) => {}
            Err(error) => last_error = Some(error.to_string()),
        }
        if Instant::now() >= deadline {
            let detail =
                last_error.map_or_else(String::new, |error| format!("; last error: {error}"));
            bail!("timed out waiting for {label}: {expression}{detail}");
        }
        sleep(Duration::from_millis(50)).await;
    }
}

/// Evaluate an expression and deserialize its JSON value.
pub async fn eval<T: serde::de::DeserializeOwned>(page: &Page, expression: &str) -> Result<T> {
    let result = page
        .evaluate(expression)
        .await
        .with_context(|| format!("evaluate {expression}"))
        .expect("e2e step");
    result
        .into_value::<T>()
        .with_context(|| format!("deserialize {expression}"))
}

/// Evaluate a JavaScript statement for its side effects.
pub async fn run_js(page: &Page, expression: &str) -> Result<()> {
    page.evaluate(expression)
        .await
        .with_context(|| format!("run {expression}"))
        .expect("e2e step");
    Ok(())
}

/// Wait until `selector` text content equals `expected`.
pub async fn wait_text(
    page: &Page,
    selector: &str,
    expected: &str,
    timeout: Duration,
) -> Result<()> {
    let expression = format!("__e2e.text({}) === {}", js_str(selector), js_str(expected));
    wait_for(
        page,
        &expression,
        timeout,
        &format!("text {selector} = {expected:?}"),
    )
    .await
}

/// Wait until `selector` matches `count` elements.
pub async fn wait_count(
    page: &Page,
    selector: &str,
    count: usize,
    timeout: Duration,
) -> Result<()> {
    let expression = format!("__e2e.count({}) === {count}", js_str(selector));
    wait_for(
        page,
        &expression,
        timeout,
        &format!("{count} elements at {selector}"),
    )
    .await
}

/// Wait until `selector` attribute equals `expected`.
pub async fn wait_attr(
    page: &Page,
    selector: &str,
    name: &str,
    expected: &str,
    timeout: Duration,
) -> Result<()> {
    let expression = format!(
        "__e2e.attr({}, {}) === {}",
        js_str(selector),
        js_str(name),
        js_str(expected)
    );
    wait_for(
        page,
        &expression,
        timeout,
        &format!("{selector}[{name}] = {expected:?}"),
    )
    .await
}

/// Wait until `selector` value equals `expected`.
pub async fn wait_value(
    page: &Page,
    selector: &str,
    expected: &str,
    timeout: Duration,
) -> Result<()> {
    let expression = format!("__e2e.value({}) === {}", js_str(selector), js_str(expected));
    wait_for(
        page,
        &expression,
        timeout,
        &format!("{selector} value = {expected:?}"),
    )
    .await
}

/// Wait until `selector` has the class `class`.
pub async fn wait_class(page: &Page, selector: &str, class: &str, timeout: Duration) -> Result<()> {
    let expression = format!("__e2e.hasClass({}, {})", js_str(selector), js_str(class));
    wait_for(
        page,
        &expression,
        timeout,
        &format!("{selector} has class {class}"),
    )
    .await
}

/// Wait until `selector` is focused.
pub async fn wait_focused(page: &Page, selector: &str, timeout: Duration) -> Result<()> {
    let expression = format!("__e2e.focused({})", js_str(selector));
    wait_for(page, &expression, timeout, &format!("{selector} focused")).await
}

/// Click an element after checking it exists.
pub async fn click(page: &Page, selector: &str) -> Result<()> {
    run_js(page, &format!("__e2e.click({})", js_str(selector))).await
}

/// Fill an input and dispatch input/change events.
pub async fn fill(page: &Page, selector: &str, value: &str) -> Result<()> {
    run_js(
        page,
        &format!("__e2e.fill({}, {})", js_str(selector), js_str(value)),
    )
    .await
}

/// Select an option and dispatch a change event.
pub async fn select(page: &Page, selector: &str, value: &str) -> Result<()> {
    run_js(
        page,
        &format!("__e2e.select({}, {})", js_str(selector), js_str(value)),
    )
    .await
}

/// Read a selector's text content.
pub async fn text(page: &Page, selector: &str) -> Result<String> {
    eval(page, &format!("__e2e.text({})", js_str(selector))).await
}

/// Count matching elements.
pub async fn count(page: &Page, selector: &str) -> Result<usize> {
    eval(page, &format!("__e2e.count({})", js_str(selector))).await
}

/// Open a fallback page with the hydration module blocked and init scripts installed.
pub async fn open_fallback_with(
    browser: &Browser,
    base_url: &str,
    init_scripts: &[&str],
) -> Result<PageSession> {
    let session = open_page(browser, base_url, &["*://*:*/*hydrate.js*"], init_scripts)
        .await
        .expect("e2e step");
    wait_for(
        &session.page,
        "Boolean(document.getElementById('generateForm'))",
        Duration::from_secs(10),
        "generate form",
    )
    .await
    .expect("e2e step");
    wait_for(
        &session.page,
        "__e2e.attr('#generateForm', 'data-server-fn') !== 'leptos'",
        Duration::from_secs(10),
        "fallback mode",
    )
    .await
    .expect("e2e step");
    wait_attr(
        &session.page,
        "#stageArt",
        "aria-busy",
        "false",
        Duration::from_secs(10),
    )
    .await
    .expect("e2e step");
    Ok(session)
}

/// Open a fallback page with the hydration module blocked.
pub async fn open_fallback(browser: &Browser, base_url: &str) -> Result<PageSession> {
    open_fallback_with(browser, base_url, &[]).await
}

/// Open a page with the hydration bundle enabled.
pub async fn open_hydrated(browser: &Browser, base_url: &str) -> Result<PageSession> {
    let session = open_page(browser, base_url, &[], &[])
        .await
        .expect("e2e step");
    wait_attr(
        &session.page,
        "#generateForm",
        "data-server-fn",
        "leptos",
        Duration::from_secs(20),
    )
    .await
    .expect("e2e step");
    Ok(session)
}

/// JavaScript source line coverage from V8 precise coverage ranges.
struct TargetCoverage {
    lines: Vec<String>,
    starts: Vec<i64>,
    covered: HashSet<u32>,
    seen: bool,
}

impl TargetCoverage {
    fn new(source: &str) -> Self {
        let lines: Vec<String> = source.lines().map(str::to_owned).collect();
        let mut starts = Vec::with_capacity(lines.len());
        let mut offset = 0i64;
        for line in &lines {
            starts.push(offset);
            offset += line.encode_utf16().count() as i64 + 1;
        }
        Self {
            lines,
            starts,
            covered: HashSet::new(),
            seen: false,
        }
    }

    fn record(&mut self, script: &ScriptCoverage) {
        self.seen = true;
        let mut ranges = Vec::new();
        for function in &script.functions {
            for range in &function.ranges {
                ranges.push((range.start_offset, range.end_offset, range.count));
            }
        }
        for (index, line) in self.lines.iter().enumerate() {
            let trimmed = line.trim_start();
            let prefix = &line[..line.len() - trimmed.len()];
            let first_offset = if trimmed.is_empty() {
                0
            } else {
                prefix.encode_utf16().count() as i64
            };
            let position = self.starts[index] + first_offset;
            if innermost_count(&ranges, position) > 0 {
                self.covered.insert(index as u32 + 1);
            }
        }
    }

    fn missing(&self) -> Vec<u32> {
        (1..=self.lines.len() as u32)
            .filter(|line| !self.covered.contains(line))
            .collect()
    }
}

fn innermost_count(ranges: &[(i64, i64, i64)], position: i64) -> i64 {
    ranges
        .iter()
        .filter(|(start, end, _)| *start <= position && position < *end)
        .min_by_key(|(start, end, _)| end - start)
        .map_or(0, |(_, _, count)| *count)
}

/// Aggregated JavaScript coverage for the static browser assets.
pub struct Coverage {
    targets: HashMap<&'static str, TargetCoverage>,
}

impl Coverage {
    /// Load source line tables for `static/app.js` and `static/hydrate.js`.
    pub fn new(root: &Path) -> Result<Self> {
        let mut targets = HashMap::new();
        for (url, path) in TARGETS {
            let source = std::fs::read_to_string(root.join(path))
                .with_context(|| format!("read {path} for coverage"))
                .expect("e2e step");
            targets.insert(url, TargetCoverage::new(&source));
        }
        Ok(Self { targets })
    }

    fn record(&mut self, scripts: &[ScriptCoverage]) -> Result<()> {
        for script in scripts {
            let key = self
                .targets
                .keys()
                .copied()
                .find(|url| script.url.ends_with(*url));
            if let Some(key) = key
                && let Some(target) = self.targets.get_mut(key)
            {
                target.record(script);
            }
        }
        Ok(())
    }

    /// Fail unless every line of every target script was executed.
    pub fn assert_complete(&self) -> Result<()> {
        let mut failures = Vec::new();
        for (url, target) in &self.targets {
            if !target.seen {
                failures.push(format!("no browser coverage collected for {url}"));
                continue;
            }
            let missing = target.missing();
            let total = target.lines.len();
            if missing.is_empty() {
                println!("{url}: {total}/{total} lines covered (100%)");
            } else {
                let list = missing
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(", ");
                failures.push(format!(
                    "{url}: {}/{total} lines covered; missing {list}",
                    total - missing.len()
                ));
            }
        }
        if failures.is_empty() {
            Ok(())
        } else {
            bail!("{}", failures.join("\n"))
        }
    }
}

/// Coverage accumulator shared by page sessions in one browser test.
pub struct CoverageCollector {
    merged: Coverage,
}

impl CoverageCollector {
    /// Create an empty merged coverage accumulator.
    pub fn new(root: &Path) -> Result<Self> {
        Ok(Self {
            merged: Coverage::new(root)?,
        })
    }

    fn record(&mut self, scripts: &[ScriptCoverage]) -> Result<()> {
        self.merged.record(scripts)
    }

    /// Assert 100% line coverage for every static script.
    pub fn assert_complete(&self) -> Result<()> {
        self.merged.assert_complete()
    }
}
