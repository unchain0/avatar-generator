use avatar_generator::{
    app, build_state, config::Config, models::AvatarOptions, models::AvatarRecord,
    models::Background, models::RoboSet, store::Store, with_http_layers_and_timeout,
};
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{header, HeaderMap, Request, StatusCode};
use axum::Router;
use chrono::{Duration as ChronoDuration, Utc};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tempfile::TempDir;
use tower::ServiceExt;
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0xDE, 0xAD, 0xBE, 0xEF,
];

fn peer() -> ConnectInfo<SocketAddr> {
    ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 51234)))
}

fn config(base_url: String, data_dir: PathBuf, rate_limit: u32) -> Config {
    Config {
        port: 0,
        data_dir,
        static_dir: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("static"),
        robohash_base: base_url,
        default_ttl_days: 1,
        cleanup_interval_secs: 600,
        max_upstream_concurrency: 10,
        rate_limit_per_minute: rate_limit,
        preview_limit_per_minute: 240,
        max_total_avatars: avatar_generator::models::MAX_TOTAL_AVATARS,
        max_total_bytes: avatar_generator::models::MAX_TOTAL_BYTES,
        archive_limit_per_minute: 10,
        archive_concurrency: 1,
        trusted_proxies: Vec::new(),
    }
}

async fn harness(server: &MockServer, rate_limit: u32) -> (Router, TempDir) {
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "image/png")
                .set_body_bytes(PNG),
        )
        .mount(server)
        .await;

    let dir = TempDir::new().unwrap();
    let settings = config(server.uri(), dir.path().to_path_buf(), rate_limit);
    let store =
        Arc::new(Store::with_limits(dir.path().to_path_buf(), settings.store_limits()).unwrap());
    (app(build_state(settings, store)), dir)
}

async fn harness_with(server: &MockServer, adjust: impl FnOnce(&mut Config)) -> (Router, TempDir) {
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "image/png")
                .set_body_bytes(PNG),
        )
        .mount(server)
        .await;

    let dir = TempDir::new().unwrap();
    let mut settings = config(server.uri(), dir.path().to_path_buf(), 100);
    adjust(&mut settings);
    let store =
        Arc::new(Store::with_limits(dir.path().to_path_buf(), settings.store_limits()).unwrap());
    (app(build_state(settings, store)), dir)
}

async fn send(app: &Router, request: Request<Body>) -> (StatusCode, HeaderMap, Vec<u8>) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes()
        .to_vec();
    (status, headers, bytes)
}

fn json_request(method: &str, uri: &str, body: Value, cookie: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .extension(peer())
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    builder.body(Body::from(body.to_string())).unwrap()
}

fn json_request_with_forwarded_for(uri: &str, body: Value, forwarded: &str) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .extension(peer())
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-forwarded-for", forwarded)
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn parse_proxies(value: &str) -> Vec<avatar_generator::proxy::Cidr> {
    avatar_generator::proxy::parse_list(value).expect("test proxy list")
}

fn get(uri: &str, cookie: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder().method("GET").uri(uri).extension(peer());
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    builder.body(Body::empty()).unwrap()
}

fn del(uri: &str, cookie: &str) -> Request<Body> {
    Request::builder()
        .method("DELETE")
        .uri(uri)
        .extension(peer())
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap()
}

fn post(uri: &str, cookie: &str) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .extension(peer())
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap()
}

fn session_cookie(headers: &HeaderMap) -> String {
    headers
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .expect("response sets a session cookie")
        .to_string()
}

#[tokio::test]
async fn healthz_returns_ok() {
    let server = MockServer::start().await;
    let (router, _dir) = harness(&server, 100).await;

    let (status, _, body) = send(&router, get("/healthz", None)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, b"ok");
}

#[tokio::test]
async fn generate_stores_and_serves_png() {
    let server = MockServer::start().await;
    let (router, dir) = harness(&server, 100).await;

    let body = json!({
        "count": 2,
        "seed": "hello",
        "set": "set2",
        "background": "bg1",
        "size": 100,
        "ttl_days": 1,
    });
    let (status, headers, bytes) =
        send(&router, json_request("POST", "/generate", body, None)).await;
    assert_eq!(status, StatusCode::OK);
    let cookie = session_cookie(&headers);

    let payload: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(payload["count"], 2);
    let avatars = payload["avatars"].as_array().unwrap();
    assert_eq!(avatars.len(), 2);

    let id = avatars[0]["id"].as_str().unwrap();
    let (status, headers, image) =
        send(&router, get(&format!("/avatar/{id}"), Some(&cookie))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers.get(header::CONTENT_TYPE).unwrap(), "image/png");
    assert_eq!(image, PNG);

    assert!(dir.path().read_dir().unwrap().count() >= 2);
}

#[tokio::test]
async fn generate_rejects_invalid_input() {
    let server = MockServer::start().await;
    let (router, _dir) = harness(&server, 100).await;

    let cases = [
        json!({"count": 0, "set": "set1", "background": "none", "size": 100}),
        json!({"count": 51, "set": "set1", "background": "none", "size": 100}),
        json!({"count": 1, "set": "set9", "background": "none", "size": 100}),
        json!({"count": 1, "set": "set1", "background": "rainbow", "size": 100}),
        json!({"count": 1, "set": "set1", "background": "none", "size": 123}),
        json!({"count": 1, "set": "set1", "background": "none", "size": 100, "ttl_days": 31}),
    ];

    for case in cases {
        let (status, _, _) = send(&router, json_request("POST", "/generate", case, None)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
}

#[tokio::test]
async fn download_all_returns_zip_for_session() {
    let server = MockServer::start().await;
    let (router, _dir) = harness(&server, 100).await;

    let body = json!({"count": 2, "seed": "zip", "set": "set1", "background": "none", "size": 100});
    let (_, headers, _) = send(&router, json_request("POST", "/generate", body, None)).await;
    let cookie = session_cookie(&headers);

    let (status, headers, zip) = send(&router, get("/download-all", Some(&cookie))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        headers.get(header::CONTENT_TYPE).unwrap(),
        "application/zip"
    );
    assert_eq!(&zip[..4], b"PK\x03\x04");
}

#[tokio::test]
async fn delete_removes_avatar_from_session() {
    let server = MockServer::start().await;
    let (router, _dir) = harness(&server, 100).await;

    let body = json!({"count": 1, "seed": "del", "set": "set1", "background": "none", "size": 100});
    let (_, headers, bytes) = send(&router, json_request("POST", "/generate", body, None)).await;
    let cookie = session_cookie(&headers);
    let payload: Value = serde_json::from_slice(&bytes).unwrap();
    let id = payload["avatars"][0]["id"].as_str().unwrap().to_string();

    let (status, _, _) = send(&router, del(&format!("/avatar/{id}"), &cookie)).await;
    assert_eq!(status, StatusCode::OK);

    let (status, _, _) = send(&router, get(&format!("/avatar/{id}"), None)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn clear_all_empties_the_session() {
    let server = MockServer::start().await;
    let (router, _dir) = harness(&server, 100).await;

    let body =
        json!({"count": 2, "seed": "clear", "set": "set1", "background": "none", "size": 100});
    let (_, headers, bytes) = send(&router, json_request("POST", "/generate", body, None)).await;
    let cookie = session_cookie(&headers);
    let payload: Value = serde_json::from_slice(&bytes).unwrap();
    let id = payload["avatars"][0]["id"].as_str().unwrap().to_string();

    let (status, _, _) = send(&router, post("/clear-all", &cookie)).await;
    assert_eq!(status, StatusCode::OK);

    let (status, _, _) = send(&router, get(&format!("/avatar/{id}"), None)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _, _) = send(&router, get("/download-all", Some(&cookie))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn index_renders_gallery_markup() {
    let server = MockServer::start().await;
    let (router, _dir) = harness(&server, 100).await;

    let (status, headers, body) = send(&router, get("/", None)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(headers.contains_key(header::SET_COOKIE));
    let html = String::from_utf8(body).unwrap();
    assert!(html.contains("generateForm"));
    assert!(html.contains("app.js"));
    assert!(html.contains("<title>Avatares RoboHash</title>"));
    assert!(html.contains(r#"rel="icon" href="/static/favicon.svg""#));
    assert!(html.contains(r#"id="stageArt""#));
    assert!(html.contains(r#"id="galleryTitle""#));
    assert!(html.contains("Nada salvo ainda"));
    assert!(html.contains("Gerador de avatares RoboHash"));
    assert!(html.contains("class=\"foot\""));
}

#[tokio::test]
async fn rate_limit_blocks_after_budget() {
    let server = MockServer::start().await;
    let (router, _dir) = harness(&server, 1).await;

    let body = json!({"count": 1, "seed": "rl", "set": "set1", "background": "none", "size": 100});
    let (first, _, _) = send(
        &router,
        json_request("POST", "/generate", body.clone(), None),
    )
    .await;
    assert_eq!(first, StatusCode::OK);

    let (second, _, _) = send(&router, json_request("POST", "/generate", body, None)).await;
    assert_eq!(second, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn encoded_traversal_id_is_not_served() {
    let server = MockServer::start().await;
    let (router, _dir) = harness(&server, 100).await;

    let (status, _, _) = send(&router, get("/avatar/%2e%2e%2f%2e%2e%2fetc%2fpasswd", None)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn same_seed_in_two_sessions_keeps_both_avatars() {
    let server = MockServer::start().await;
    let (router, _dir) = harness(&server, 100).await;

    let body =
        json!({"count": 1, "seed": "shared", "set": "set1", "background": "none", "size": 100});
    let (_, first_headers, first_body) = send(
        &router,
        json_request("POST", "/generate", body.clone(), None),
    )
    .await;
    let (_, second_headers, second_body) =
        send(&router, json_request("POST", "/generate", body, None)).await;

    let first_cookie = session_cookie(&first_headers);
    let second_cookie = session_cookie(&second_headers);
    let first_id = parse_id(&first_body);
    let second_id = parse_id(&second_body);

    assert_ne!(first_id, second_id);

    let (status, _, _) = send(
        &router,
        get(&format!("/avatar/{first_id}"), Some(&first_cookie)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, _) = send(
        &router,
        get(&format!("/avatar/{second_id}"), Some(&second_cookie)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, _, _) = send(&router, del(&format!("/avatar/{first_id}"), &second_cookie)).await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "another session must not delete"
    );
}

// New tests for improved coverage

#[tokio::test]
async fn index_renders_english_when_lang_cookie_set() {
    let server = MockServer::start().await;
    let (router, _dir) = harness(&server, 100).await;

    let cookie = "lang=en";
    let (status, _headers, body) = send(&router, get("/", Some(cookie))).await;
    assert_eq!(status, StatusCode::OK);
    let html = String::from_utf8(body).unwrap();
    assert!(html.contains("RoboHash Avatar Generator"));
    assert!(html.contains("Generate avatars"));
    assert!(html.contains("Download ZIP"));
}

#[tokio::test]
async fn static_file_serves_js_and_css() {
    let server = MockServer::start().await;
    let (router, _dir) = harness(&server, 100).await;

    let (status, headers, body) = send(&router, get("/static/app.js", None)).await;
    assert_eq!(status, StatusCode::OK);
    let js_content_type = headers.get(header::CONTENT_TYPE).unwrap().to_str().unwrap();
    assert!(
        js_content_type.contains("javascript"),
        "JS content type: {js_content_type}"
    );
    assert!(!body.is_empty());

    let (status, headers, body) = send(&router, get("/static/style.css", None)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers.get(header::CONTENT_TYPE).unwrap(), "text/css");
    assert!(!body.is_empty());
}

#[tokio::test]
async fn static_file_serves_favicon_assets() {
    let server = MockServer::start().await;
    let (router, _dir) = harness(&server, 100).await;

    let (status, headers, body) = send(&router, get("/static/favicon.svg", None)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers.get(header::CONTENT_TYPE).unwrap(), "image/svg+xml");
    assert!(!body.is_empty());

    let (status, _, body) = send(&router, get("/static/favicon.ico", None)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!body.is_empty());
}

#[tokio::test]
async fn static_file_rejects_missing_file() {
    let server = MockServer::start().await;
    let (router, _dir) = harness(&server, 100).await;

    let (status, _, _) = send(&router, get("/static/nonexistent.js", None)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn generate_rejects_upstream_error() {
    let server = MockServer::start().await;
    // Mock returns 500
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;

    let dir = TempDir::new().unwrap();
    let store = Arc::new(Store::new(dir.path().to_path_buf()).unwrap());
    let state = build_state(config(server.uri(), dir.path().to_path_buf(), 100), store);
    let router = app(state);

    let body = json!({"count": 1, "seed": "err", "set": "set1", "background": "none", "size": 100});
    let (status, _, _) = send(&router, json_request("POST", "/generate", body, None)).await;
    // Should return BAD_GATEWAY when no avatars could be generated
    assert_eq!(status, StatusCode::BAD_GATEWAY);
}

#[tokio::test]
async fn download_returns_not_found_for_missing_avatar() {
    let server = MockServer::start().await;
    let (router, _dir) = harness(&server, 100).await;

    let (status, _, _) = send(
        &router,
        get("/download/00000000-0000-0000-0000-000000000000", None),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn delete_returns_not_found_for_missing_avatar() {
    let server = MockServer::start().await;
    let (router, _dir) = harness(&server, 100).await;

    let (status, _, _) = send(
        &router,
        del(
            "/avatar/00000000-0000-0000-0000-000000000000",
            "avatar_session_id=test",
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn clear_all_returns_ok_for_empty_session() {
    let server = MockServer::start().await;
    let (router, _dir) = harness(&server, 100).await;

    let cookie = "avatar_session_id=empty-session";
    let (status, _, body) = send(&router, post("/clear-all", cookie)).await;
    assert_eq!(status, StatusCode::OK);
    let payload: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(payload["removed"], 0);
    assert!(payload["success"].as_bool().unwrap());
}

#[tokio::test]
async fn avatar_endpoint_returns_not_found_for_invalid_uuid() {
    let server = MockServer::start().await;
    let (router, _dir) = harness(&server, 100).await;

    let (status, _, _) = send(&router, get("/avatar/not-a-uuid", None)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn security_headers_present_on_all_responses() {
    let server = MockServer::start().await;
    let (router, _dir) = harness(&server, 100).await;

    // Test healthz endpoint
    let (_, headers, _) = send(&router, get("/healthz", None)).await;
    assert!(headers.contains_key("content-security-policy"));
    assert!(headers.contains_key("strict-transport-security"));
    assert_eq!(headers.get("x-content-type-options").unwrap(), "nosniff");
    assert_eq!(headers.get("referrer-policy").unwrap(), "same-origin");
    assert_eq!(headers.get("x-frame-options").unwrap(), "DENY");
    assert!(headers.contains_key("permissions-policy"));

    // Test index endpoint
    let (_, headers, _) = send(&router, get("/", None)).await;
    assert!(headers.contains_key("content-security-policy"));
}

#[tokio::test]
async fn generate_returns_too_many_requests_when_rate_limited() {
    let server = MockServer::start().await;
    let (router, _dir) = harness(&server, 1).await;

    let body = json!({"count": 1, "seed": "rl", "set": "set1", "background": "none", "size": 100});
    let (first, _, _) = send(
        &router,
        json_request("POST", "/generate", body.clone(), None),
    )
    .await;
    assert_eq!(first, StatusCode::OK);

    let (second, _, _) = send(&router, json_request("POST", "/generate", body, None)).await;
    assert_eq!(second, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn download_all_returns_not_found_for_empty_session() {
    let server = MockServer::start().await;
    let (router, _dir) = harness(&server, 100).await;

    let cookie = "avatar_session_id=empty-session";
    let (status, _, _) = send(&router, get("/download-all", Some(cookie))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn index_sets_session_cookie() {
    let server = MockServer::start().await;
    let (router, _dir) = harness(&server, 100).await;

    let (_, headers, _) = send(&router, get("/", None)).await;
    let cookie = headers.get(header::SET_COOKIE).unwrap().to_str().unwrap();
    assert!(cookie.starts_with("avatar_session_id="));
    assert!(cookie.contains("HttpOnly"));
    assert!(cookie.contains("SameSite=Lax"));
    assert!(cookie.contains("Secure"));
}

#[tokio::test]
async fn index_defaults_to_pt_br_when_lang_cookie_missing() {
    let server = MockServer::start().await;
    let (router, _dir) = harness(&server, 100).await;

    let (_, _headers, body) = send(&router, get("/", None)).await;
    let html = String::from_utf8(body).unwrap();
    // Default language is pt-BR
    assert!(html.contains("Gerador de Avatares RoboHash"));
    assert!(html.contains("Gerar avatares"));
    assert!(html.contains("Baixar ZIP"));
}

#[tokio::test]
async fn generate_respects_forwarded_header_from_a_trusted_proxy() {
    let server = MockServer::start().await;
    let dir = TempDir::new().unwrap();
    let store = Arc::new(Store::new(dir.path().to_path_buf()).unwrap());
    let mut cfg = config(server.uri(), dir.path().to_path_buf(), 100);
    cfg.trusted_proxies = parse_proxies("127.0.0.1/32");
    let state = build_state(cfg, store);
    let router = app(state);

    // Mock upstream
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "image/png")
                .set_body_bytes(PNG),
        )
        .mount(&server)
        .await;

    let builder = Request::builder()
        .method("POST")
        .uri("/generate")
        .extension(peer())
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-forwarded-for", "1.2.3.4");
    let req = builder
        .body(Body::from(
            json!({"count": 1, "set": "set1", "background": "none", "size": 100}).to_string(),
        ))
        .unwrap();

    let (status, _, _) = send(&router, req).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn preview_proxies_a_png_without_a_session() {
    let server = MockServer::start().await;
    let (router, _dir) = harness(&server, 100).await;

    let (status, headers, body) = send(
        &router,
        get("/preview?set=set2&background=bg1&size=200", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers.get(header::CONTENT_TYPE).unwrap(), "image/png");
    assert_eq!(body, PNG);

    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    let url = requests[0].url.to_string();
    assert!(url.contains("set=set2"), "upstream url: {url}");
    assert!(url.contains("size=200x200"), "upstream url: {url}");
    assert!(url.contains("bgset=bg1"), "upstream url: {url}");
}

#[tokio::test]
async fn preview_accepts_thumbnail_sizes_outside_the_avatar_list() {
    let server = MockServer::start().await;
    let (router, _dir) = harness(&server, 100).await;

    let (status, _, _) = send(
        &router,
        get("/preview?set=set1&background=none&size=120", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn preview_rejects_unknown_options() {
    let server = MockServer::start().await;
    let (router, _dir) = harness(&server, 100).await;

    for uri in [
        "/preview?set=set9&size=200",
        "/preview?set=set1&background=rainbow&size=200",
        "/preview?set=set1&size=8",
        "/preview?set=set1&size=2048",
    ] {
        let (status, _, _) = send(&router, get(uri, None)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}");
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn preview_is_served_from_cache_after_the_first_render() {
    let server = MockServer::start().await;
    let (router, _dir) = harness(&server, 100).await;

    for _ in 0..3 {
        let (status, _, body) = send(
            &router,
            get("/preview?set=set1&background=bg1&size=120", None),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, PNG);
    }
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn preview_has_its_own_budget() {
    let server = MockServer::start().await;
    // Generation budget of one request must not cap a page of previews.
    let (router, _dir) = harness(&server, 1).await;

    let (status, _, _) = send(&router, get("/preview?set=set1&size=200", None)).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, _) = send(&router, get("/preview?set=set2&size=200", None)).await;
    assert_eq!(status, StatusCode::OK);

    // Previews did not spend the generation budget, which still allows one call.
    let body =
        json!({"count": 1, "seed": "budget", "set": "set1", "background": "none", "size": 100});
    let (status, _, _) = send(
        &router,
        json_request("POST", "/generate", body.clone(), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, _) = send(&router, json_request("POST", "/generate", body, None)).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn warm_previews_fills_the_cache_for_the_first_page() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "image/png")
                .set_body_bytes(PNG),
        )
        .mount(&server)
        .await;
    let dir = TempDir::new().unwrap();
    let store = Arc::new(Store::new(dir.path().to_path_buf()).unwrap());
    let state = build_state(config(server.uri(), dir.path().to_path_buf(), 100), store);
    let router = app(state.clone());

    avatar_generator::handlers::warm_previews(state).await;
    let warmed = server.received_requests().await.unwrap().len();
    assert_eq!(warmed, 8, "five sets, two extra backgrounds and the stage");

    let (status, _, _) = send(
        &router,
        get("/preview?set=set3&background=bg1&size=120", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        server.received_requests().await.unwrap().len(),
        warmed,
        "a warmed preview is served from cache"
    );
}

#[tokio::test]
async fn preview_reports_a_misconfigured_renderer() {
    let dir = TempDir::new().unwrap();
    let store = Arc::new(Store::new(dir.path().to_path_buf()).unwrap());
    let state = build_state(
        config("not a url".to_string(), dir.path().to_path_buf(), 100),
        store,
    );
    let router = app(state);

    let (status, _, _) = send(&router, get("/preview?set=set1&size=120", None)).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
}

#[tokio::test]
async fn preview_returns_bad_gateway_when_upstream_fails() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(525))
        .mount(&server)
        .await;
    let dir = TempDir::new().unwrap();
    let store = Arc::new(Store::new(dir.path().to_path_buf()).unwrap());
    let state = build_state(config(server.uri(), dir.path().to_path_buf(), 100), store);
    let router = app(state);

    let (status, _, _) = send(&router, get("/preview?set=set1&size=200", None)).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
}

fn parse_id(body: &[u8]) -> String {
    let payload: Value = serde_json::from_slice(body).unwrap();
    payload["avatars"][0]["id"].as_str().unwrap().to_string()
}

fn chmod(path: &std::path::Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    let mut permissions = std::fs::metadata(path).unwrap().permissions();
    permissions.set_mode(mode);
    std::fs::set_permissions(path, permissions).unwrap();
}

fn first_png(dir: &std::path::Path) -> PathBuf {
    std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.extension().is_some_and(|extension| extension == "png"))
        .expect("generated png")
}

async fn generate_one(app: &Router) -> (String, String) {
    let (status, headers, body) = send(
        app,
        json_request(
            "POST",
            "/generate",
            json!({ "count": 1, "set": "set1", "background": "none", "size": 100 }),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let payload: Value = serde_json::from_slice(&body).unwrap();
    let id = payload["avatars"][0]["id"].as_str().unwrap().to_string();
    (session_cookie(&headers), id)
}

#[tokio::test]
async fn generate_rejects_a_misconfigured_renderer_base() {
    let dir = TempDir::new().unwrap();
    let store = Arc::new(Store::new(dir.path().to_path_buf()).unwrap());
    let state = build_state(
        config("not a url".to_string(), dir.path().to_path_buf(), 30),
        store,
    );
    let app = app(state);

    let (status, _, body) = send(
        &app,
        json_request(
            "POST",
            "/generate",
            json!({ "count": 1, "set": "set1", "background": "none", "size": 100 }),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(String::from_utf8_lossy(&body).contains("misconfigured"));
}

#[tokio::test]
async fn generate_reports_bad_gateway_when_storage_cannot_persist() {
    let server = MockServer::start().await;
    let (app, dir) = harness(&server, 30).await;
    chmod(dir.path(), 0o555);

    let (status, _, body) = send(
        &app,
        json_request(
            "POST",
            "/generate",
            json!({ "count": 1, "set": "set1", "background": "none", "size": 100 }),
            None,
        ),
    )
    .await;
    chmod(dir.path(), 0o755);

    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert!(String::from_utf8_lossy(&body).contains("no avatars"));
}

#[tokio::test]
async fn avatar_and_download_report_read_failures() {
    let server = MockServer::start().await;
    let (app, dir) = harness(&server, 30).await;
    let (cookie, id) = generate_one(&app).await;
    let png = first_png(dir.path());
    chmod(&png, 0o000);

    let (avatar_status, _, _) = send(&app, get(&format!("/avatar/{id}"), Some(&cookie))).await;
    let (download_status, _, _) = send(&app, get(&format!("/download/{id}"), Some(&cookie))).await;

    chmod(&png, 0o644);
    assert_eq!(avatar_status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(download_status, StatusCode::INTERNAL_SERVER_ERROR);
}

#[tokio::test]
async fn clear_all_and_delete_report_persistence_failures() {
    let server = MockServer::start().await;
    let (app, dir) = harness(&server, 30).await;
    let (cookie, id) = generate_one(&app).await;
    chmod(dir.path(), 0o555);

    let (clear_status, _, _) = send(&app, post("/clear-all", &cookie)).await;
    let (delete_status, _, _) = send(&app, del(&format!("/avatar/{id}"), &cookie)).await;
    chmod(dir.path(), 0o755);

    assert_eq!(clear_status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(delete_status, StatusCode::INTERNAL_SERVER_ERROR);
}

#[tokio::test]
async fn download_all_rejects_an_archive_over_the_limit() {
    let server = MockServer::start().await;
    let (app, dir) = harness(&server, 30).await;
    let (cookie, _) = generate_one(&app).await;
    let png = first_png(dir.path());
    let file = std::fs::OpenOptions::new().write(true).open(&png).unwrap();
    file.set_len(100 * 1024 * 1024 + 1).unwrap();
    drop(file);

    let (status, _, body) = send(&app, get("/download-all", Some(&cookie))).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert!(String::from_utf8_lossy(&body).contains("archive too large"));
}

#[tokio::test]
async fn static_files_report_read_failures_and_directories() {
    let subscriber = tracing_subscriber::fmt()
        .with_writer(std::io::sink)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let dir = TempDir::new().unwrap();
    let static_dir = TempDir::new().unwrap();
    let secret = static_dir.path().join("locked.js");
    std::fs::write(&secret, b"x").unwrap();
    chmod(&secret, 0o000);
    std::fs::create_dir(static_dir.path().join("folder")).unwrap();

    let store = Arc::new(Store::new(dir.path().to_path_buf()).unwrap());
    let mut settings = config(
        "https://example.com".to_string(),
        dir.path().to_path_buf(),
        30,
    );
    settings.static_dir = static_dir.path().to_path_buf();
    let app = app(build_state(settings, store));

    let (locked_status, _, _) = send(&app, get("/static/locked.js", None)).await;
    let (folder_status, _, _) = send(&app, get("/static/folder", None)).await;
    chmod(&secret, 0o644);

    assert_eq!(locked_status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(folder_status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn generate_reports_the_session_capacity_limit() {
    let server = MockServer::start().await;
    let (app, _dir) = harness(&server, 1000).await;
    let payload = json!({ "count": 50, "set": "set1", "background": "none", "size": 100 });

    let (first, headers, _) = send(
        &app,
        json_request("POST", "/generate", payload.clone(), None),
    )
    .await;
    assert_eq!(first, StatusCode::OK);
    let cookie = session_cookie(&headers);

    let (second, _, _) = send(
        &app,
        json_request("POST", "/generate", payload, Some(&cookie)),
    )
    .await;
    assert_eq!(second, StatusCode::OK);

    let extra = json_request(
        "POST",
        "/generate",
        json!({ "count": 1, "set": "set1", "background": "none", "size": 100 }),
        Some(&cookie),
    );
    let (third, _, body) = send(&app, extra).await;

    assert_eq!(third, StatusCode::TOO_MANY_REQUESTS);
    assert!(String::from_utf8_lossy(&body).contains("maximum avatar cap"));
}

#[tokio::test]
async fn preview_reports_its_own_rate_limit() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "image/png")
                .set_body_bytes(PNG),
        )
        .mount(&server)
        .await;

    let dir = TempDir::new().unwrap();
    let store = Arc::new(Store::new(dir.path().to_path_buf()).unwrap());
    let mut settings = config(server.uri(), dir.path().to_path_buf(), 1000);
    settings.preview_limit_per_minute = 1;
    let app = app(build_state(settings, store));

    let (first, _, _) = send(
        &app,
        get("/preview?set=set1&background=none&size=120", None),
    )
    .await;
    let (second, _, body) = send(
        &app,
        get("/preview?set=set1&background=none&size=160", None),
    )
    .await;

    assert_eq!(first, StatusCode::OK);
    assert_eq!(second, StatusCode::TOO_MANY_REQUESTS);
    assert!(String::from_utf8_lossy(&body).contains("rate limit"));
}

#[tokio::test]
async fn download_serves_the_png_as_an_attachment() {
    let server = MockServer::start().await;
    let (app, _dir) = harness(&server, 30).await;
    let (cookie, id) = generate_one(&app).await;

    let (status, headers, bytes) = send(&app, get(&format!("/download/{id}"), Some(&cookie))).await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers.get(header::CONTENT_TYPE).unwrap(), "image/png");
    assert_eq!(
        headers.get(header::CONTENT_DISPOSITION).unwrap(),
        &format!("attachment; filename=\"{id}.png\"")
    );
    assert_eq!(bytes, PNG);
}

#[tokio::test]
async fn download_all_reports_an_unreadable_avatar_instead_of_partial_zip() {
    let server = MockServer::start().await;
    let (app, dir) = harness(&server, 30).await;
    let (cookie, _id) = generate_one(&app).await;
    let png = first_png(dir.path());
    chmod(&png, 0o000);

    let (status, _, _) = send(&app, get("/download-all", Some(&cookie))).await;
    chmod(&png, 0o644);

    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
}

#[tokio::test]
async fn static_read_failures_stay_500_without_a_logging_subscriber() {
    let dir = TempDir::new().unwrap();
    let static_dir = TempDir::new().unwrap();
    let locked = static_dir.path().join("locked.css");
    std::fs::write(&locked, b"x").unwrap();
    chmod(&locked, 0o000);

    let store = Arc::new(Store::new(dir.path().to_path_buf()).unwrap());
    let mut settings = config(
        "https://example.com".to_string(),
        dir.path().to_path_buf(),
        30,
    );
    settings.static_dir = static_dir.path().to_path_buf();
    let app = app(build_state(settings, store));

    let (status, _, _) = send(&app, get("/static/locked.css", None)).await;
    chmod(&locked, 0o644);

    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
}

#[tokio::test]
async fn static_requests_without_a_static_directory_are_not_found() {
    let dir = TempDir::new().unwrap();
    let store = Arc::new(Store::new(dir.path().to_path_buf()).unwrap());
    let mut settings = config(
        "https://example.com".to_string(),
        dir.path().to_path_buf(),
        30,
    );
    settings.static_dir = dir.path().join("missing");
    let app = app(build_state(settings, store));

    let (status, _, _) = send(&app, get("/static/app.js", None)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn preview_reports_a_closed_renderer_slot() {
    let dir = TempDir::new().unwrap();
    let store = Arc::new(Store::new(dir.path().to_path_buf()).unwrap());
    let state = build_state(
        config(
            "http://127.0.0.1:9".to_string(),
            dir.path().to_path_buf(),
            30,
        ),
        store,
    );
    state.semaphore.close();
    let app = app(state);

    let (status, _, body) = send(
        &app,
        get("/preview?set=set1&background=none&size=120", None),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert!(String::from_utf8_lossy(&body).contains("preview unavailable"));
}

#[tokio::test]
async fn warm_previews_fills_every_first_page_key() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "image/png")
                .set_body_bytes(PNG),
        )
        .expect(8)
        .mount(&server)
        .await;
    let dir = TempDir::new().unwrap();
    let store = Arc::new(Store::new(dir.path().to_path_buf()).unwrap());
    let state = build_state(config(server.uri(), dir.path().to_path_buf(), 30), store);

    avatar_generator::handlers::warm_previews(state.clone()).await;
    server.verify().await;

    let app = app(state);
    let (status, _, body) =
        send(&app, get("/preview?set=set1&background=bg1&size=300", None)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, PNG);
    server.verify().await;
}

#[tokio::test]
async fn generate_rejects_a_ttl_longer_than_a_week() {
    let server = MockServer::start().await;
    let (app, _dir) = harness(&server, 100).await;
    let body = |ttl: u32| json!({"count": 1, "seed": "ttl", "set": "set1", "background": "none", "size": 100, "ttl_days": ttl});

    let (rejected, _, payload) = send(&app, json_request("POST", "/generate", body(8), None)).await;
    assert_eq!(rejected, StatusCode::BAD_REQUEST);
    assert!(String::from_utf8_lossy(&payload).contains("between 1 and 7"));

    let (accepted, _, _) = send(&app, json_request("POST", "/generate", body(7), None)).await;
    assert_eq!(accepted, StatusCode::OK);

    let (_, _, html) = send(&app, get("/", None)).await;
    assert!(String::from_utf8_lossy(&html).contains(r#"max="7""#));
}

#[tokio::test]
async fn rate_limit_spends_the_avatar_budget_not_the_request_count() {
    let server = MockServer::start().await;
    let (app, _dir) = harness(&server, 3).await;
    let body =
        json!({"count": 2, "seed": "budget", "set": "set1", "background": "none", "size": 100});

    let (first, _, _) = send(&app, json_request("POST", "/generate", body.clone(), None)).await;
    assert_eq!(first, StatusCode::OK);

    let (second, _, _) = send(&app, json_request("POST", "/generate", body, None)).await;
    assert_eq!(second, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn storage_count_quota_refuses_a_full_store_with_507() {
    let server = MockServer::start().await;
    let (app, _dir) = harness_with(&server, |settings| settings.max_total_avatars = 2).await;
    let body = |count: u32| json!({"count": count, "seed": "quota", "set": "set1", "background": "none", "size": 100});

    let (fits, headers, _) = send(&app, json_request("POST", "/generate", body(2), None)).await;
    assert_eq!(fits, StatusCode::OK);
    let cookie = session_cookie(&headers);

    let (full, _, payload) = send(
        &app,
        json_request("POST", "/generate", body(1), Some(&cookie)),
    )
    .await;
    assert_eq!(full, StatusCode::INSUFFICIENT_STORAGE);
    assert!(String::from_utf8_lossy(&payload).contains("count quota"));
}

#[tokio::test]
async fn storage_byte_quota_refuses_the_save_with_507() {
    let server = MockServer::start().await;
    let (app, _dir) = harness_with(&server, |settings| settings.max_total_bytes = 4).await;
    let body =
        json!({"count": 1, "seed": "bytes", "set": "set1", "background": "none", "size": 100});

    let (status, _, payload) = send(&app, json_request("POST", "/generate", body, None)).await;
    assert_eq!(status, StatusCode::INSUFFICIENT_STORAGE);
    assert!(String::from_utf8_lossy(&payload).contains("byte quota"));
}

#[tokio::test]
async fn download_all_has_its_own_rate_limit() {
    let server = MockServer::start().await;
    let (app, _dir) = harness_with(&server, |settings| settings.archive_limit_per_minute = 1).await;
    let (cookie, _) = generate_one(&app).await;

    let (first, _, _) = send(&app, get("/download-all", Some(&cookie))).await;
    assert_eq!(first, StatusCode::OK);

    let (second, _, payload) = send(&app, get("/download-all", Some(&cookie))).await;
    assert_eq!(second, StatusCode::TOO_MANY_REQUESTS);
    assert!(String::from_utf8_lossy(&payload).contains("archive rate limit"));
}

#[tokio::test]
async fn download_all_refuses_while_another_archive_holds_the_slot() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "image/png")
                .set_body_bytes(PNG),
        )
        .mount(&server)
        .await;
    let dir = TempDir::new().unwrap();
    let settings = config(server.uri(), dir.path().to_path_buf(), 100);
    let store =
        Arc::new(Store::with_limits(dir.path().to_path_buf(), settings.store_limits()).unwrap());
    let state = build_state(settings, store);
    let app = app(state.clone());
    let (cookie, _) = generate_one(&app).await;

    let _held = state
        .archive_semaphore
        .clone()
        .try_acquire_owned()
        .expect("the archive slot starts free");
    let (status, _, payload) = send(&app, get("/download-all", Some(&cookie))).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert!(String::from_utf8_lossy(&payload).contains("another archive"));
}

#[tokio::test]
async fn expired_avatars_are_not_served_listed_or_archived() {
    let server = MockServer::start().await;
    let dir = TempDir::new().unwrap();
    let settings = config(server.uri(), dir.path().to_path_buf(), 100);
    let store =
        Arc::new(Store::with_limits(dir.path().to_path_buf(), settings.store_limits()).unwrap());
    let expired = AvatarRecord {
        id: "018f0000-0000-7000-8000-000000000001".to_string(),
        seed: "expired".to_string(),
        options: AvatarOptions {
            set: RoboSet::Set1,
            background: Background::None,
            size: 100,
        },
        created_at: Utc::now() - ChronoDuration::days(2),
        expires_at: Utc::now() - ChronoDuration::days(1),
        session_id: "expired-session".to_string(),
        bytes: 0,
    };
    let id = expired.id.clone();
    store.save(expired, PNG).unwrap();
    let app = app(build_state(settings, store));
    let cookie = "avatar_session_id=expired-session";

    let (avatar, _, _) = send(&app, get(&format!("/avatar/{id}"), Some(cookie))).await;
    assert_eq!(avatar, StatusCode::NOT_FOUND);
    let (download, _, _) = send(&app, get(&format!("/download/{id}"), Some(cookie))).await;
    assert_eq!(download, StatusCode::NOT_FOUND);
    let (archive, _, _) = send(&app, get("/download-all", Some(cookie))).await;
    assert_eq!(archive, StatusCode::NOT_FOUND);
    let (_, _, html) = send(&app, get("/", Some(cookie))).await;
    assert!(!String::from_utf8_lossy(&html).contains(&id));
}

#[tokio::test]
async fn security_headers_are_present_on_the_timeout_response() {
    let slow = Router::new().route(
        "/slow",
        axum::routing::get(|| async {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            "late"
        }),
    );
    let app = with_http_layers_and_timeout(slow, std::time::Duration::from_millis(20));
    let request = Request::builder().uri("/slow").body(Body::empty()).unwrap();

    let (status, headers, _) = send(&app, request).await;
    assert_eq!(status, StatusCode::REQUEST_TIMEOUT);
    assert!(headers.contains_key("content-security-policy"));
    assert_eq!(headers.get("x-content-type-options").unwrap(), "nosniff");
}

#[tokio::test]
async fn a_full_batch_fits_in_a_fresh_budget() {
    let server = MockServer::start().await;
    let (app, _dir) = harness_with(&server, |settings| settings.rate_limit_per_minute = 60).await;
    let body =
        json!({"count": 50, "seed": "full", "set": "set1", "background": "none", "size": 100});

    let (status, _, payload) = send(&app, json_request("POST", "/generate", body, None)).await;
    assert_eq!(status, StatusCode::OK);
    let payload: Value = serde_json::from_slice(&payload).unwrap();
    assert_eq!(payload["count"], 50);
}

#[tokio::test]
async fn gallery_card_has_an_empty_alt_and_each_action_names_its_avatar() {
    let server = MockServer::start().await;
    let (app, _dir) = harness(&server, 100).await;
    let body =
        json!({"count": 1, "seed": "card", "set": "set1", "background": "none", "size": 100});
    let (status, headers, payload) =
        send(&app, json_request("POST", "/generate", body, None)).await;
    assert_eq!(status, StatusCode::OK);
    let payload: Value = serde_json::from_slice(&payload).unwrap();
    let id = payload["avatars"][0]["id"].as_str().unwrap();
    let short = payload["avatars"][0]["seed_short"].as_str().unwrap();
    let cookie = session_cookie(&headers);

    let (status, _, html) = send(&app, get("/", Some(&cookie))).await;
    assert_eq!(status, StatusCode::OK);
    let html = String::from_utf8(html).unwrap();

    assert!(
        html.contains(&format!(r#"<img src="/avatar/{id}" alt="" loading="lazy""#)),
        "the card image must be decorative; set, background and seed are text"
    );
    assert!(!html.contains(r#"alt="Avatar "#));
    assert!(html.contains(&format!(r#"aria-label="Baixar avatar {short}""#)));
    assert!(html.contains(&format!(r#"aria-label="Excluir avatar {short}""#)));
}

#[tokio::test]
async fn quantity_label_states_the_allowed_range_in_both_languages() {
    let server = MockServer::start().await;
    let (app, _dir) = harness(&server, 100).await;

    let (_, _, html) = send(&app, get("/", None)).await;
    let html = String::from_utf8(html).unwrap();
    assert!(html.contains(r#"<p class="hint" id="count-hint">1 a 50</p>"#));
    assert!(html.contains(r#"aria-describedby="count-hint""#));

    let (_, _, html) = send(&app, get("/", Some("lang=en"))).await;
    let html = String::from_utf8(html).unwrap();
    assert!(html.contains(r#"<p class="hint" id="count-hint">1 to 50</p>"#));
    assert!(html.contains(r#"<nav class="lang" aria-label="Language">"#));
}

#[tokio::test]
async fn index_announces_the_new_tab_and_translates_the_nav_label() {
    let server = MockServer::start().await;
    let (app, _dir) = harness(&server, 100).await;

    let (_, _, html) = send(&app, get("/", None)).await;
    let html = String::from_utf8(html).unwrap();
    assert!(html.contains(r#"<nav class="lang" aria-label="Idioma">"#));
    assert!(html.contains(r#"aria-label="Português (PT)""#));
    assert!(html.contains("(abre em nova aba)"));
    assert!(html.contains(r#"id="gallery" class="grid">"#));
}

fn srgb_channel(value: u8) -> f64 {
    let channel = f64::from(value) / 255.0;
    if channel <= 0.04045 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

fn relative_luminance(hex: &str) -> f64 {
    let channel = |index: usize| {
        u8::from_str_radix(&hex[index..index + 2], 16).expect("two hex digits per channel")
    };
    0.2126 * srgb_channel(channel(0))
        + 0.7152 * srgb_channel(channel(2))
        + 0.0722 * srgb_channel(channel(4))
}

fn contrast_ratio(foreground: &str, background: &str) -> f64 {
    let (a, b) = (
        relative_luminance(foreground),
        relative_luminance(background),
    );
    let (lighter, darker) = if a > b { (a, b) } else { (b, a) };
    (lighter + 0.05) / (darker + 0.05)
}

#[test]
fn field_border_token_meets_the_non_text_contrast_floor() {
    let css =
        std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("static/style.css"))
            .expect("the stylesheet ships with the app");
    let declaration = css
        .lines()
        .find(|line| line.trim_start().starts_with("--line-strong:"))
        .expect("--line-strong is declared in :root");
    let hex = declaration
        .split('#')
        .nth(1)
        .expect("the token is a hex colour")
        .trim_end_matches(';')
        .trim();
    assert_eq!(hex.len(), 6, "the token must be a six-digit hex colour");

    let ratio = contrast_ratio(hex, "ffffff");
    assert!(
        ratio >= 4.37,
        "--line-strong #{hex} on white is {ratio:.2}:1, below the 4.37:1 asked for"
    );
}

#[tokio::test]
async fn another_session_cannot_read_or_download_a_foreign_avatar() {
    let server = MockServer::start().await;
    let (app, _dir) = harness(&server, 100).await;
    let (cookie_a, id) = generate_one(&app).await;
    let cookie_b = "avatar_session_id=018f0000-0000-7000-8000-0000000000bb";

    // Session B knows the id but does not own it: the answer is the same 404
    // the delete path gives, so it never confirms that the id exists.
    let (read_b, _, body_b) = send(&app, get(&format!("/avatar/{id}"), Some(cookie_b))).await;
    assert_eq!(read_b, StatusCode::NOT_FOUND);
    assert_eq!(String::from_utf8_lossy(&body_b), "avatar not found");

    let (download_b, _, body_b) = send(&app, get(&format!("/download/{id}"), Some(cookie_b))).await;
    assert_eq!(download_b, StatusCode::NOT_FOUND);
    assert_eq!(String::from_utf8_lossy(&body_b), "avatar not found");

    let (delete_b, _, _) = send(&app, del(&format!("/avatar/{id}"), cookie_b)).await;
    assert_eq!(delete_b, StatusCode::NOT_FOUND);

    // The owner keeps both reads.
    let (read_a, _, bytes_a) = send(&app, get(&format!("/avatar/{id}"), Some(&cookie_a))).await;
    assert_eq!(read_a, StatusCode::OK);
    assert_eq!(bytes_a, PNG);

    let (download_a, headers_a, bytes_dl) =
        send(&app, get(&format!("/download/{id}"), Some(&cookie_a))).await;
    assert_eq!(download_a, StatusCode::OK);
    assert_eq!(bytes_dl, PNG);
    assert_eq!(headers_a.get(header::CONTENT_TYPE).unwrap(), "image/png");
}

#[tokio::test]
async fn a_lost_png_is_not_found_even_for_its_owner() {
    let server = MockServer::start().await;
    let (app, dir) = harness(&server, 100).await;
    let (cookie, id) = generate_one(&app).await;
    std::fs::remove_file(dir.path().join(format!("{id}.png"))).unwrap();

    let (avatar, _, _) = send(&app, get(&format!("/avatar/{id}"), Some(&cookie))).await;
    assert_eq!(avatar, StatusCode::NOT_FOUND);
    let (download, _, _) = send(&app, get(&format!("/download/{id}"), Some(&cookie))).await;
    assert_eq!(download, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn preview_rejects_sizes_outside_the_renderer_range() {
    let server = MockServer::start().await;
    let (app, _dir) = harness(&server, 100).await;

    for size in [15, 1025] {
        let (status, _, body) = send(
            &app,
            get(
                &format!("/preview?set=set1&background=none&size={size}"),
                None,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "size {size}");
        assert_eq!(
            String::from_utf8_lossy(&body),
            format!("invalid size {size}, allowed: 16..=1024")
        );
    }
}

#[tokio::test]
async fn gallery_card_says_that_the_timestamp_is_the_expiry() {
    let server = MockServer::start().await;
    let (app, _dir) = harness(&server, 100).await;
    let (cookie, _id) = generate_one(&app).await;

    let (_, _, body) = send(&app, get("/", Some(&cookie))).await;
    let html = String::from_utf8(body).unwrap();
    assert!(
        html.contains(" · expira em "),
        "the Portuguese card must label the timestamp as the expiry"
    );

    let english = format!("{cookie}; lang=en");
    let (_, _, body) = send(&app, get("/", Some(&english))).await;
    let html = String::from_utf8(body).unwrap();
    assert!(
        html.contains(" · expires "),
        "the English card must label the timestamp as the expiry"
    );
}

#[tokio::test]
async fn index_carries_translated_native_validation_messages() {
    let server = MockServer::start().await;
    let (app, _dir) = harness(&server, 100).await;

    let (_, _, body) = send(&app, get("/", None)).await;
    let html = String::from_utf8(body).unwrap();
    assert!(html.contains(r#"data-msg-invalid="Informe uma quantidade entre 1 e 50.""#));
    assert!(html.contains(r#"data-msg-ttl-invalid="Informe dias entre 1 e 7.""#));

    let (_, _, body) = send(&app, get("/", Some("lang=en"))).await;
    let html = String::from_utf8(body).unwrap();
    assert!(html.contains(r#"data-msg-invalid="Enter a count between 1 and 50.""#));
    assert!(html.contains(r#"data-msg-ttl-invalid="Enter days between 1 and 7.""#));
}

// The rate-limit key must not be chosen by the client: a peer that is not a
// configured proxy cannot buy a fresh bucket by rewriting X-Forwarded-For.
#[tokio::test]
async fn forged_forwarded_for_does_not_open_a_new_bucket() {
    let server = MockServer::start().await;
    // The trusted list names a proxy range the test peer is not in, which is
    // exactly the internet case: headers present, sender unproven.
    let (router, _dir) = harness_with(&server, |cfg| {
        cfg.trusted_proxies = parse_proxies("203.0.113.0/24");
        cfg.rate_limit_per_minute = 1;
    })
    .await;

    let body =
        json!({"count": 1, "seed": "spoof", "set": "set1", "background": "none", "size": 100});
    let (first, _, _) = send(
        &router,
        json_request("POST", "/generate", body.clone(), None),
    )
    .await;
    assert_eq!(first, StatusCode::OK);

    let (second, _, _) = send(
        &router,
        json_request_with_forwarded_for("/generate", body, "203.0.113.201"),
    )
    .await;
    assert_eq!(
        second,
        StatusCode::TOO_MANY_REQUESTS,
        "a forged X-Forwarded-For must not buy a new rate-limit bucket"
    );
}

/// The other half of the rule: from a configured proxy, the header is the
/// client identity, so two forwarded addresses get two budgets.
#[tokio::test]
async fn trusted_proxy_forwarded_for_separates_buckets() {
    let server = MockServer::start().await;
    let (router, _dir) = harness_with(&server, |cfg| {
        cfg.trusted_proxies = parse_proxies("127.0.0.1/32");
        cfg.rate_limit_per_minute = 1;
    })
    .await;

    let body =
        json!({"count": 1, "seed": "budget", "set": "set1", "background": "none", "size": 100});
    let (first, _, _) = send(
        &router,
        json_request_with_forwarded_for("/generate", body.clone(), "198.51.100.7"),
    )
    .await;
    assert_eq!(first, StatusCode::OK);

    let (second, _, _) = send(
        &router,
        json_request_with_forwarded_for("/generate", body, "198.51.100.8"),
    )
    .await;
    assert_eq!(second, StatusCode::OK);
}

#[tokio::test]
async fn ttl_field_states_its_range_and_the_gallery_title_takes_focus() {
    let server = MockServer::start().await;
    let (app, _dir) = harness(&server, 100).await;

    let (_, _, body) = send(&app, get("/", None)).await;
    let html = String::from_utf8(body).unwrap();
    assert!(html.contains(r#"<p class="hint" id="ttl-hint">1 a 7 dias</p>"#));
    assert!(html.contains(r#"aria-describedby="ttl-hint""#));
    assert!(html.contains(r#"<h2 id="galleryTitle" tabindex="-1">"#));

    let (_, _, body) = send(&app, get("/", Some("lang=en"))).await;
    let html = String::from_utf8(body).unwrap();
    assert!(html.contains(r#"<p class="hint" id="ttl-hint">1 to 7 days</p>"#));
}

#[tokio::test]
async fn delete_confirmation_and_button_carry_the_avatar_seed() {
    let server = MockServer::start().await;
    let (app, _dir) = harness(&server, 100).await;
    let body =
        json!({"count": 1, "seed": "named", "set": "set1", "background": "none", "size": 100});
    let (status, headers, payload) =
        send(&app, json_request("POST", "/generate", body, None)).await;
    assert_eq!(status, StatusCode::OK);
    let payload: Value = serde_json::from_slice(&payload).unwrap();
    let short = payload["avatars"][0]["seed_short"].as_str().unwrap();
    let cookie = session_cookie(&headers);

    let (_, _, body) = send(&app, get("/", Some(&cookie))).await;
    let html = String::from_utf8(body).unwrap();
    assert!(html.contains(r#"data-confirm-delete="Excluir o avatar {seed}?""#));
    assert!(html.contains(&format!(r#"data-seed="{short}""#)));
}

#[tokio::test]
async fn leptos_slice_renders_the_expected_html_without_touching_existing_routes() {
    let server = MockServer::start().await;
    let (app, _dir) = harness(&server, 100).await;

    let (status, headers, body) = send(&app, get("/__leptos", None)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        headers.get(header::CONTENT_TYPE).unwrap(),
        "text/html; charset=utf-8"
    );
    assert_eq!(
        String::from_utf8(body).unwrap(),
        r#"<main class="slice"><h1>Leptos slice</h1><p id="slice-status">ok</p></main>"#
    );

    // The routes the app already served keep answering as before.
    let (health, _, health_body) = send(&app, get("/healthz", None)).await;
    assert_eq!(health, StatusCode::OK);
    assert_eq!(health_body, b"ok");
    let (index, _, index_body) = send(&app, get("/", None)).await;
    assert_eq!(index, StatusCode::OK);
    assert!(String::from_utf8_lossy(&index_body).contains("Gerador de avatares RoboHash"));
}

#[tokio::test]
async fn archive_states_are_translated_in_the_page() {
    let server = MockServer::start().await;
    let (app, _dir) = harness(&server, 100).await;

    let (_, _, body) = send(&app, get("/", None)).await;
    let html = String::from_utf8(body).unwrap();
    assert!(html.contains(r#"data-msg-archive-empty="Não há avatares para baixar.""#));
    assert!(html.contains(r#"data-msg-rate-limited="Muitos pedidos. Tente de novo em um minuto.""#));
    assert!(html.contains(r#"data-msg-archive-ready="ZIP baixado.""#));

    let (_, _, body) = send(&app, get("/", Some("lang=en"))).await;
    let html = String::from_utf8(body).unwrap();
    assert!(html.contains(r#"data-msg-archive-empty="There are no avatars to download.""#));
    assert!(html.contains(r#"data-msg-rate-limited="Too many requests. Try again in a minute.""#));
    assert!(html.contains(r#"data-msg-archive-ready="ZIP downloaded.""#));
}
