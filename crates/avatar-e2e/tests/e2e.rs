mod support;

use anyhow::{Context, Result};
use chromiumoxide::browser::Browser;
use serde_json::{Value, json};
use std::time::Duration;
use support::{
    BrowserHarness, CoverageCollector, PageSession, TestServer, click, count, eval, fill, js_str,
    open_fallback, open_fallback_with, open_hydrated, run_js, select, text, wait_attr, wait_class,
    wait_count, wait_focused, wait_for, wait_text, wait_value, workspace_root,
};
use tokio::time::sleep;

const SHORT: Duration = Duration::from_secs(5);
const CARD: Duration = Duration::from_secs(15);
const HYDRATE: Duration = Duration::from_secs(20);

const STORAGE_FAILURE_JS: &str = r#"
(() => {
  const fail = () => { throw new Error("storage disabled"); };
  Storage.prototype.setItem = fail;
  Storage.prototype.getItem = fail;
  Storage.prototype.removeItem = fail;
})();
"#;

const CORRUPT_STATE_JS: &str = r#"
sessionStorage.setItem("avatar-form-state", "{not-json");
"#;

#[tokio::test]
async fn public_api_static_assets_and_session_routes_work_end_to_end() -> Result<()> {
    let server = TestServer::start().await.expect("e2e step");
    let client = reqwest::Client::new();
    let base = server.base_url.as_str();

    let health = client
        .get(format!("{base}/healthz"))
        .send()
        .await
        .expect("e2e step");
    assert_eq!(health.status().as_u16(), 200);
    assert_eq!(health.text().await?, "ok");

    let index: Value = client
        .get(format!("{base}/api/v1"))
        .send()
        .await?
        .json()
        .await
        .expect("e2e step");
    assert_eq!(index["openapi"], "/api/v1/openapi.json");
    assert_eq!(
        index["endpoints"]
            .as_array()
            .context("API index endpoints array")?
            .len(),
        3
    );

    let openapi: Value = client
        .get(format!("{base}/api/v1/openapi.json"))
        .send()
        .await?
        .json()
        .await
        .expect("e2e step");
    assert_eq!(openapi["openapi"], "3.1.0");
    assert!(openapi["paths"]["/api/v1/avatars/{seed}"].is_object());

    let avatar_response = client
        .get(format!(
            "{base}/api/v1/avatars/e2e-api?set=set2&bg=bg1&size=120"
        ))
        .send()
        .await
        .expect("e2e step");
    assert_eq!(avatar_response.status().as_u16(), 200);
    let content_type = avatar_response
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .context("avatar content-type")
        .expect("e2e step");
    assert!(content_type.contains("image/png"));
    let etag = avatar_response
        .headers()
        .get("etag")
        .and_then(|value| value.to_str().ok())
        .context("avatar etag")?
        .to_owned();
    assert!(is_quoted_sha256(&etag), "unexpected etag: {etag}");
    let avatar_bytes = avatar_response.bytes().await.expect("e2e step");
    assert!(!avatar_bytes.is_empty());

    let not_modified = client
        .get(format!(
            "{base}/api/v1/avatars/e2e-api?set=set2&bg=bg1&size=120"
        ))
        .header("if-none-match", &etag)
        .send()
        .await
        .expect("e2e step");
    assert_eq!(not_modified.status().as_u16(), 304);

    let metadata: Value = client
        .get(format!("{base}/api/v1/avatars/e2e-api/metadata?size=120"))
        .send()
        .await?
        .json()
        .await
        .expect("e2e step");
    let sha256 = metadata["sha256"]
        .as_str()
        .context("metadata sha256")
        .expect("e2e step");
    assert_eq!(sha256.len(), 64);
    assert_eq!(metadata["width"], 120);

    let batch: Value = client
        .post(format!("{base}/api/v1/batches"))
        .json(&json!({
            "seed": "e2e-batch",
            "count": 2,
            "set": "set3",
            "background": "bg2",
            "size": 120,
        }))
        .send()
        .await?
        .json()
        .await
        .expect("e2e step");
    assert_eq!(batch["count"], 2);
    assert_eq!(
        batch["avatars"]
            .as_array()
            .context("batch avatars array")?
            .len(),
        2
    );

    let invalid = client
        .post(format!("{base}/api/v1/batches"))
        .json(&json!({ "count": 51 }))
        .send()
        .await
        .expect("e2e step");
    assert_eq!(invalid.status().as_u16(), 400);
    let invalid_body: Value = invalid.json().await.expect("e2e step");
    assert_eq!(invalid_body["code"], "invalid_count");

    let leptos = client
        .get(format!("{base}/__leptos"))
        .send()
        .await
        .expect("e2e step");
    assert!(leptos.status().is_success());
    assert!(leptos.text().await?.contains("Avatar generator"));

    let css = client
        .get(format!("{base}/static/style.css"))
        .send()
        .await
        .expect("e2e step");
    assert!(css.status().is_success());
    assert!(
        css.headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.contains("text/css"))
    );

    let bundle = client
        .get(format!("{base}/pkg/avatar-leptos.js"))
        .send()
        .await
        .expect("e2e step");
    assert!(bundle.status().is_success());
    assert!(
        bundle
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.contains("javascript"))
    );

    session_routes_work_end_to_end(&client, base).await
}

async fn session_routes_work_end_to_end(client: &reqwest::Client, base: &str) -> Result<()> {
    let generated = client
        .post(format!("{base}/generate"))
        .json(&json!({
            "count": 2,
            "seed": "e2e-session",
            "set": "set1",
            "background": "bg1",
            "size": 100,
            "ttl_days": 1,
        }))
        .send()
        .await
        .expect("e2e step");
    assert_eq!(generated.status().as_u16(), 200);
    let cookie = generated
        .headers()
        .get("set-cookie")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .context("session cookie")?
        .to_owned();
    let payload: Value = generated.json().await.expect("e2e step");
    let avatars = payload["avatars"]
        .as_array()
        .context("avatars array")
        .expect("e2e step");
    assert_eq!(avatars.len(), 2);
    let id = avatars[0]["id"]
        .as_str()
        .context("avatar id")
        .expect("e2e step");

    let anonymous = client
        .get(format!("{base}/avatar/{id}"))
        .send()
        .await
        .expect("e2e step");
    assert_eq!(anonymous.status().as_u16(), 404);

    let owned = client
        .get(format!("{base}/avatar/{id}"))
        .header("cookie", &cookie)
        .send()
        .await
        .expect("e2e step");
    assert_eq!(owned.status().as_u16(), 200);
    let owned_bytes = owned.bytes().await.expect("e2e step");
    assert!(owned_bytes.starts_with(b"\x89PNG\r\n\x1a\n"));

    let download = client
        .get(format!("{base}/download/{id}"))
        .header("cookie", &cookie)
        .send()
        .await
        .expect("e2e step");
    assert_eq!(download.status().as_u16(), 200);

    let archive = client
        .get(format!("{base}/download-all"))
        .header("cookie", &cookie)
        .send()
        .await
        .expect("e2e step");
    assert_eq!(archive.status().as_u16(), 200);
    assert!(
        archive
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.contains("application/zip"))
    );
    assert!(archive.bytes().await?.starts_with(b"PK\x03\x04"));

    let deleted = client
        .delete(format!("{base}/avatar/{id}"))
        .header("cookie", &cookie)
        .send()
        .await
        .expect("e2e step");
    assert_eq!(deleted.status().as_u16(), 200);
    let gone = client
        .get(format!("{base}/avatar/{id}"))
        .header("cookie", &cookie)
        .send()
        .await
        .expect("e2e step");
    assert_eq!(gone.status().as_u16(), 404);

    let cleared = client
        .post(format!("{base}/clear-all"))
        .header("cookie", &cookie)
        .send()
        .await
        .expect("e2e step");
    assert_eq!(cleared.status().as_u16(), 200);
    Ok(())
}

fn is_quoted_sha256(value: &str) -> bool {
    value.len() == 66
        && value.starts_with('"')
        && value.ends_with('"')
        && value[1..65].bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[tokio::test]
async fn browser_flows_cover_the_ui_and_static_javascript() -> Result<()> {
    let server = TestServer::start().await.expect("e2e step");
    let browser = BrowserHarness::launch().await.expect("e2e step");
    let mut coverage = CoverageCollector::new(&workspace_root()).expect("e2e step");

    ui_load_and_state_restore(&browser.browser, &server.base_url, &mut coverage)
        .await
        .expect("e2e step");
    ui_preview_generation(&browser.browser, &server.base_url, &mut coverage)
        .await
        .expect("e2e step");
    ui_invalid_count_and_errors(&browser.browser, &server.base_url, &mut coverage)
        .await
        .expect("e2e step");
    ui_delete_flows(&browser.browser, &server.base_url, &mut coverage)
        .await
        .expect("e2e step");
    ui_clear_all_flows(&browser.browser, &server.base_url, &mut coverage)
        .await
        .expect("e2e step");
    ui_archive_flows(&browser.browser, &server.base_url, &mut coverage)
        .await
        .expect("e2e step");
    ui_preview_failures(&browser.browser, &server.base_url, &mut coverage)
        .await
        .expect("e2e step");
    ui_language_and_guards(&browser.browser, &server.base_url, &mut coverage)
        .await
        .expect("e2e step");
    ui_storage_failures(&browser.browser, &server.base_url, &mut coverage)
        .await
        .expect("e2e step");
    ui_corrupt_form_state(&browser.browser, &server.base_url, &mut coverage)
        .await
        .expect("e2e step");
    ui_hydrated_flow(&browser.browser, &server.base_url, &mut coverage)
        .await
        .expect("e2e step");

    coverage.assert_complete().expect("e2e step");
    browser.close().await
}

async fn ui_load_and_state_restore(
    browser: &Browser,
    base_url: &str,
    coverage: &mut CoverageCollector,
) -> Result<()> {
    let session = open_fallback(browser, base_url).await.expect("e2e step");
    let page = &session.page;
    wait_text(page, "h1", "Gerador de avatares", SHORT)
        .await
        .expect("e2e step");
    wait_text(page, "#generateBtn", "Gerar", SHORT)
        .await
        .expect("e2e step");
    wait_class(page, "#stageArt", "stage-art", SHORT)
        .await
        .expect("e2e step");
    wait_for(
        page,
        "__e2e.visible('#currentPreview')",
        SHORT,
        "current preview visible",
    )
    .await
    .expect("e2e step");
    wait_attr(page, ".tile img", "data-default-alt", "", SHORT)
        .await
        .expect("e2e step");

    run_js(
        page,
        "document.getElementById('count').dispatchEvent(new Event('invalid'))",
    )
    .await
    .expect("e2e step");
    wait_for(
        page,
        "document.getElementById('count').validity.customError === true",
        SHORT,
        "invalid count message",
    )
    .await
    .expect("e2e step");
    fill(page, "#count", "1").await.expect("e2e step");
    wait_for(
        page,
        "document.getElementById('count').validity.customError === false",
        SHORT,
        "count validity cleared",
    )
    .await
    .expect("e2e step");

    run_js(
        page,
        r#"sessionStorage.setItem("avatar-form-state", JSON.stringify({set:"set2",background:"bg2",seed:"restored",count:"3",size:"200",ttl:"4"}))"#,
    )
    .await.expect("e2e step");
    session.capture(coverage).await.expect("e2e step");
    session.reload().await.expect("e2e step");
    wait_value(page, "#set", "set2", SHORT)
        .await
        .expect("e2e step");
    wait_value(page, "#background", "bg2", SHORT)
        .await
        .expect("e2e step");
    wait_value(page, "#seed", "restored", SHORT)
        .await
        .expect("e2e step");
    wait_value(page, "#count", "3", SHORT)
        .await
        .expect("e2e step");
    wait_value(page, "#size", "200", SHORT)
        .await
        .expect("e2e step");
    wait_value(page, "#ttl_days", "4", SHORT)
        .await
        .expect("e2e step");

    run_js(
        page,
        r#"sessionStorage.setItem("avatar-form-state", JSON.stringify({set:"set2",background:"bg2",seed:"unknown-size",count:"3",size:"999",ttl:"4"}))"#,
    )
    .await.expect("e2e step");
    session.capture(coverage).await.expect("e2e step");
    session.reload().await.expect("e2e step");
    wait_value(page, "#seed", "unknown-size", SHORT)
        .await
        .expect("e2e step");
    wait_value(page, "#size", "50", SHORT)
        .await
        .expect("e2e step");
    session.finish(coverage).await
}

async fn ui_preview_generation(
    browser: &Browser,
    base_url: &str,
    coverage: &mut CoverageCollector,
) -> Result<()> {
    let session = open_fallback(browser, base_url).await.expect("e2e step");
    let page = &session.page;
    run_js(
        page,
        r#"(() => {
          const group = document.getElementById("setPreview");
          const selected = group.querySelector('[role="radio"][aria-checked="true"]');
          group.dispatchEvent(new KeyboardEvent("keydown", { key: "a", bubbles: true }));
          group.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
          selected.focus();
          selected.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
        })()"#,
    )
    .await
    .expect("e2e step");
    wait_value(page, "#set", "set2", SHORT)
        .await
        .expect("e2e step");
    wait_attr(page, r#"[data-set="set2"]"#, "aria-checked", "true", SHORT)
        .await
        .expect("e2e step");
    wait_focused(page, r#"[data-set="set2"]"#, SHORT)
        .await
        .expect("e2e step");
    run_js(
        page,
        r#"(() => {
          const tile = document.querySelector('[data-set="set2"]');
          tile.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowLeft", bubbles: true }));
          document.querySelector('[data-set="set1"]').focus();
          document.querySelector('[data-set="set1"]').dispatchEvent(new KeyboardEvent("keydown", { key: "End", bubbles: true }));
          document.querySelector('[data-set="set5"]').focus();
          document.querySelector('[data-set="set5"]').dispatchEvent(new KeyboardEvent("keydown", { key: "Home", bubbles: true }));
        })()"#,
    )
    .await
    .expect("e2e step");
    wait_value(page, "#set", "set1", SHORT)
        .await
        .expect("e2e step");
    click(page, r#"[data-set="set3"]"#).await.expect("e2e step");
    wait_value(page, "#set", "set3", SHORT)
        .await
        .expect("e2e step");
    click(page, r#"[data-background="bg2"]"#)
        .await
        .expect("e2e step");
    wait_value(page, "#background", "bg2", SHORT)
        .await
        .expect("e2e step");
    select(page, "#size", "200").await.expect("e2e step");
    wait_text(page, "#previewSize", "200 × 200 px", SHORT)
        .await
        .expect("e2e step");
    fill(page, "#seed", "e2e-success").await.expect("e2e step");
    fill(page, "#count", "2").await.expect("e2e step");
    wait_text(page, "#generateBtn", "Gerar avatares", SHORT)
        .await
        .expect("e2e step");
    fill(page, "#count", "1").await.expect("e2e step");
    wait_text(page, "#generateBtn", "Gerar", SHORT)
        .await
        .expect("e2e step");
    fill(page, "#ttl_days", "2").await.expect("e2e step");
    session.block_navigation();
    click(page, "#generateBtn").await.expect("e2e step");
    session
        .wait_navigation_blocked(CARD)
        .await
        .expect("e2e step");
    session.capture(coverage).await.expect("e2e step");
    session.release_navigation();
    session.reload().await.expect("e2e step");
    wait_count(page, ".card", 1, CARD).await.expect("e2e step");
    wait_text(page, "#status", "Avatares gerados.", SHORT)
        .await
        .expect("e2e step");
    wait_value(page, "#seed", "e2e-success", SHORT)
        .await
        .expect("e2e step");
    wait_value(page, "#set", "set3", SHORT)
        .await
        .expect("e2e step");
    wait_value(page, "#background", "bg2", SHORT)
        .await
        .expect("e2e step");
    wait_attr(page, ".card .download", "download", "", SHORT)
        .await
        .expect("e2e step");
    wait_for(
        page,
        "(__e2e.attr('.card img', 'src') || '').includes('/avatar/')",
        SHORT,
        "card avatar image",
    )
    .await
    .expect("e2e step");
    session.finish(coverage).await
}

async fn ui_invalid_count_and_errors(
    browser: &Browser,
    base_url: &str,
    coverage: &mut CoverageCollector,
) -> Result<()> {
    let session = open_fallback(browser, base_url).await.expect("e2e step");
    let page = &session.page;
    run_js(
        page,
        "document.getElementById('generateForm').noValidate = true",
    )
    .await
    .expect("e2e step");
    fill(page, "#count", "0").await.expect("e2e step");
    click(page, "#generateBtn").await.expect("e2e step");
    wait_text(
        page,
        "#status",
        "Informe uma quantidade entre 1 e 50.",
        SHORT,
    )
    .await
    .expect("e2e step");
    wait_attr(page, "#count", "aria-invalid", "true", SHORT)
        .await
        .expect("e2e step");
    wait_attr(
        page,
        "#count",
        "aria-describedby",
        "count-hint status",
        SHORT,
    )
    .await
    .expect("e2e step");
    wait_focused(page, "#count", SHORT).await.expect("e2e step");

    fill(page, "#count", "1").await.expect("e2e step");
    run_js(
        page,
        "(() => { __e2e.mockGenerate(); window.__generateStatus = 429; window.__generateDelay = 250; return true; })()",
    )
    .await
    .expect("e2e step");
    click(page, "#generateBtn").await.expect("e2e step");
    wait_text(page, "#generateBtn", "Gerando…", SHORT)
        .await
        .expect("e2e step");
    wait_text(
        page,
        "#status",
        "Muitos pedidos. Tente de novo em um minuto.",
        SHORT,
    )
    .await
    .expect("e2e step");
    wait_text(page, "#generateBtn", "Gerar", SHORT)
        .await
        .expect("e2e step");
    wait_for(
        page,
        "!document.getElementById('generateBtn').disabled",
        SHORT,
        "generate enabled",
    )
    .await
    .expect("e2e step");
    run_js(
        page,
        "window.__generateStatus = 500; window.__generateDelay = 0",
    )
    .await
    .expect("e2e step");
    click(page, "#generateBtn").await.expect("e2e step");
    wait_text(page, "#status", "Algo deu errado. Tente novamente.", SHORT)
        .await
        .expect("e2e step");
    wait_for(
        page,
        "!document.getElementById('generateBtn').disabled",
        SHORT,
        "generate enabled",
    )
    .await
    .expect("e2e step");
    session.finish(coverage).await
}

async fn ui_delete_flows(
    browser: &Browser,
    base_url: &str,
    coverage: &mut CoverageCollector,
) -> Result<()> {
    let session = open_fallback(browser, base_url).await.expect("e2e step");
    let page = &session.page;
    generate_reload(&session, coverage, 2, "e2e-delete")
        .await
        .expect("e2e step");

    run_js(page, "__e2e.setConfirm(false)")
        .await
        .expect("e2e step");
    click(page, ".card .remove").await.expect("e2e step");
    sleep(Duration::from_millis(150)).await;
    assert_eq!(count(page, ".card").await?, 2);

    run_js(page, "__e2e.setConfirm(true)")
        .await
        .expect("e2e step");
    click(page, ".card .remove").await.expect("e2e step");
    wait_count(page, ".card", 1, CARD).await.expect("e2e step");
    wait_text(page, "#status", "Avatar excluído.", SHORT)
        .await
        .expect("e2e step");
    wait_focused(page, ".card .remove", SHORT)
        .await
        .expect("e2e step");

    run_js(
        page,
        "(() => { __e2e.mockDelete(); window.__deleteMode = 'fail'; return true; })()",
    )
    .await
    .expect("e2e step");
    click(page, ".card .remove").await.expect("e2e step");
    wait_text(page, "#status", "Algo deu errado. Tente novamente.", SHORT)
        .await
        .expect("e2e step");
    assert_eq!(count(page, ".card").await?, 1);
    run_js(page, "window.__deleteMode = 'pass'")
        .await
        .expect("e2e step");
    session.block_navigation();
    click(page, ".card .remove").await.expect("e2e step");
    session
        .wait_navigation_blocked(CARD)
        .await
        .expect("e2e step");
    session.capture(coverage).await.expect("e2e step");
    session.release_navigation();
    session.reload().await.expect("e2e step");
    wait_count(page, ".card", 0, CARD).await.expect("e2e step");
    wait_text(page, "#status", "Avatar excluído.", SHORT)
        .await
        .expect("e2e step");
    wait_focused(page, "#galleryTitle", SHORT)
        .await
        .expect("e2e step");
    session.finish(coverage).await
}

async fn ui_clear_all_flows(
    browser: &Browser,
    base_url: &str,
    coverage: &mut CoverageCollector,
) -> Result<()> {
    let session = open_fallback(browser, base_url).await.expect("e2e step");
    let page = &session.page;
    generate_reload(&session, coverage, 1, "e2e-clear")
        .await
        .expect("e2e step");

    run_js(page, "__e2e.setConfirm(false)")
        .await
        .expect("e2e step");
    click(page, "#clearAllBtn").await.expect("e2e step");
    sleep(Duration::from_millis(150)).await;
    assert_eq!(count(page, ".card").await?, 1);

    run_js(
        page,
        "(() => { __e2e.setConfirm(true); __e2e.mockClear(); window.__clearMode = 'fail'; return true; })()",
    )
    .await.expect("e2e step");
    click(page, "#clearAllBtn").await.expect("e2e step");
    wait_text(page, "#status", "Algo deu errado. Tente novamente.", SHORT)
        .await
        .expect("e2e step");
    assert_eq!(count(page, ".card").await?, 1);
    run_js(page, "window.__clearMode = 'pass'")
        .await
        .expect("e2e step");
    session.block_navigation();
    click(page, "#clearAllBtn").await.expect("e2e step");
    session
        .wait_navigation_blocked(CARD)
        .await
        .expect("e2e step");
    session.capture(coverage).await.expect("e2e step");
    session.release_navigation();
    session.reload().await.expect("e2e step");
    wait_count(page, ".card", 0, CARD).await.expect("e2e step");
    wait_text(page, "#status", "Sessão limpa.", SHORT)
        .await
        .expect("e2e step");
    wait_focused(page, "#galleryTitle", SHORT)
        .await
        .expect("e2e step");
    session.finish(coverage).await
}

async fn ui_archive_flows(
    browser: &Browser,
    base_url: &str,
    coverage: &mut CoverageCollector,
) -> Result<()> {
    let session = open_fallback(browser, base_url).await.expect("e2e step");
    let page = &session.page;
    generate_reload(&session, coverage, 1, "e2e-download")
        .await
        .expect("e2e step");
    run_js(
        page,
        "(() => { __e2e.captureDownloads(); __e2e.mockArchive(); return true; })()",
    )
    .await
    .expect("e2e step");
    click(page, "#downloadAllBtn").await.expect("e2e step");
    wait_text(page, "#status", "ZIP baixado.", SHORT)
        .await
        .expect("e2e step");
    wait_for(
        page,
        "!document.getElementById('downloadAllBtn').disabled",
        SHORT,
        "download enabled",
    )
    .await
    .expect("e2e step");
    wait_for(
        page,
        "window.__downloads && window.__downloads.length === 1",
        SHORT,
        "download recorded",
    )
    .await
    .expect("e2e step");
    let downloads: Vec<Value> = eval(page, "window.__downloads").await.expect("e2e step");
    assert_eq!(downloads[0]["download"], "avatars.zip");
    assert!(
        downloads[0]["href"]
            .as_str()
            .is_some_and(|href| href.starts_with("blob:"))
    );

    for (mode, expected) in [
        ("404", "Não há avatares para baixar."),
        ("429", "Muitos pedidos. Tente de novo em um minuto."),
        ("429-retry", "Muitos pedidos. Tente de novo em 30 s."),
        ("503-json", "25"),
        ("503-bad-json", "Algo deu errado. Tente novamente."),
        ("500", "Algo deu errado. Tente novamente."),
    ] {
        run_js(page, &format!("window.__archiveMode = {}", js_str(mode)))
            .await
            .expect("e2e step");
        click(page, "#downloadAllBtn").await.expect("e2e step");
        wait_for(
            page,
            &format!(
                "(__e2e.text('#status') || '').includes({})",
                js_str(expected)
            ),
            SHORT,
            &format!("archive status for {mode}"),
        )
        .await
        .expect("e2e step");
        wait_for(
            page,
            "!document.getElementById('downloadAllBtn').disabled",
            SHORT,
            "download enabled",
        )
        .await
        .expect("e2e step");
    }
    session.finish(coverage).await
}

async fn ui_preview_failures(
    browser: &Browser,
    base_url: &str,
    coverage: &mut CoverageCollector,
) -> Result<()> {
    let session = open_fallback(browser, base_url).await.expect("e2e step");
    let page = &session.page;
    run_js(
        page,
        r#"(() => {
          document.querySelectorAll('.tile img').forEach((image) => { image.src = '/static/missing.png'; });
          document.getElementById('currentPreview').src = '/static/missing.png';
          return true;
        })()"#,
    )
    .await.expect("e2e step");
    wait_for(
        page,
        "document.querySelector('.tile.unavailable') !== null",
        SHORT,
        "preview tile unavailable",
    )
    .await
    .expect("e2e step");
    wait_attr(
        page,
        ".tile",
        "data-preview-error",
        "Prévia indisponível",
        SHORT,
    )
    .await
    .expect("e2e step");
    wait_class(page, "#stageArt", "unavailable", SHORT)
        .await
        .expect("e2e step");
    wait_attr(page, "#stageArt", "aria-busy", "false", SHORT)
        .await
        .expect("e2e step");

    run_js(
        page,
        "document.querySelector('.tile img').src = '/static/favicon.svg'",
    )
    .await
    .expect("e2e step");
    wait_for(
        page,
        "!document.querySelector('.tile').classList.contains('unavailable')",
        SHORT,
        "preview tile recovered",
    )
    .await
    .expect("e2e step");
    session.finish(coverage).await
}

async fn ui_language_and_guards(
    browser: &Browser,
    base_url: &str,
    coverage: &mut CoverageCollector,
) -> Result<()> {
    let session = open_fallback(browser, base_url).await.expect("e2e step");
    let page = &session.page;
    session.block_navigation();
    click(page, r#"nav.lang button[data-lang="en"]"#)
        .await
        .expect("e2e step");
    session
        .wait_navigation_blocked(CARD)
        .await
        .expect("e2e step");
    session.capture(coverage).await.expect("e2e step");
    session.release_navigation();
    session.reload().await.expect("e2e step");
    wait_text(page, "h1", "Avatar generator", SHORT)
        .await
        .expect("e2e step");
    wait_attr(page, "#count", "aria-describedby", "count-hint", SHORT)
        .await
        .expect("e2e step");
    session.block_navigation();
    click(page, r#"nav.lang button[data-lang="pt-br"]"#)
        .await
        .expect("e2e step");
    session
        .wait_navigation_blocked(CARD)
        .await
        .expect("e2e step");
    session.capture(coverage).await.expect("e2e step");
    session.release_navigation();
    session.reload().await.expect("e2e step");
    wait_text(page, "h1", "Gerador de avatares", SHORT)
        .await
        .expect("e2e step");

    run_js(
        page,
        "(() => { document.getElementById('generateForm').dataset.serverFn = 'leptos'; return true; })()",
    )
    .await.expect("e2e step");
    run_js(
        page,
        "(() => { document.getElementById('generateForm').dispatchEvent(new SubmitEvent('submit', { bubbles: true, cancelable: true })); return true; })()",
    )
    .await.expect("e2e step");
    sleep(Duration::from_millis(150)).await;
    assert_eq!(text(page, "#status").await?, "");
    click(page, r#"nav.lang button[data-lang="en"]"#)
        .await
        .expect("e2e step");
    sleep(Duration::from_millis(250)).await;
    assert_eq!(text(page, "h1").await?, "Gerador de avatares");
    session.finish(coverage).await
}

async fn ui_storage_failures(
    browser: &Browser,
    base_url: &str,
    coverage: &mut CoverageCollector,
) -> Result<()> {
    let session = open_fallback_with(browser, base_url, &[STORAGE_FAILURE_JS])
        .await
        .expect("e2e step");
    let page = &session.page;
    generate_reload(&session, coverage, 1, "e2e-storage")
        .await
        .expect("e2e step");
    wait_count(page, ".card", 1, CARD).await.expect("e2e step");
    assert_eq!(text(page, "#status").await?, "");
    session.finish(coverage).await
}

async fn ui_corrupt_form_state(
    browser: &Browser,
    base_url: &str,
    coverage: &mut CoverageCollector,
) -> Result<()> {
    let session = open_fallback_with(browser, base_url, &[CORRUPT_STATE_JS])
        .await
        .expect("e2e step");
    let page = &session.page;
    wait_value(page, "#seed", "", SHORT)
        .await
        .expect("e2e step");
    wait_value(page, "#set", "set1", SHORT)
        .await
        .expect("e2e step");
    session.finish(coverage).await
}

async fn ui_hydrated_flow(
    browser: &Browser,
    base_url: &str,
    coverage: &mut CoverageCollector,
) -> Result<()> {
    let session = open_hydrated(browser, base_url).await.expect("e2e step");
    let page = &session.page;
    fill(page, "#seed", "e2e-hydrated").await.expect("e2e step");
    fill(page, "#count", "1").await.expect("e2e step");
    click(page, "#generateBtn").await.expect("e2e step");
    sleep(Duration::from_millis(300)).await;
    wait_count(page, ".card", 1, HYDRATE)
        .await
        .expect("e2e step");
    wait_attr(page, "#generateForm", "data-server-fn", "leptos", HYDRATE)
        .await
        .expect("e2e step");
    session.block_navigation();
    click(page, r#"nav.lang button[data-lang="en"]"#)
        .await
        .expect("e2e step");
    session
        .wait_navigation_blocked(CARD)
        .await
        .expect("e2e step");
    session.capture(coverage).await.expect("e2e step");
    session.release_navigation();
    session.reload().await.expect("e2e step");
    wait_text(page, "h1", "Avatar generator", SHORT)
        .await
        .expect("e2e step");
    session.finish(coverage).await
}

async fn generate_reload(
    session: &PageSession,
    coverage: &mut CoverageCollector,
    count: usize,
    seed: &str,
) -> Result<()> {
    let page = &session.page;
    fill(page, "#seed", seed).await.expect("e2e step");
    fill(page, "#count", &count.to_string())
        .await
        .expect("e2e step");
    session.block_navigation();
    click(page, "#generateBtn").await.expect("e2e step");
    session
        .wait_navigation_blocked(CARD)
        .await
        .expect("e2e step");
    session.capture(coverage).await.expect("e2e step");
    session.release_navigation();
    session.reload().await.expect("e2e step");
    wait_count(page, ".card", count, CARD)
        .await
        .expect("e2e step");
    Ok(())
}
