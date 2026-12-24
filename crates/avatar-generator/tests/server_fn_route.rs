//! The index form's server function: the same generation core as `/generate`.

mod common;

use avatar_generator::{
    app, build_state, config::Config, config::DEFAULT_DATABASE_URL, store::Limits,
};
use axum::{
    Router,
    body::Body,
    http::{HeaderMap, Request, StatusCode, header},
};
use common::TestDb;
use http_body_util::BodyExt;
use std::net::SocketAddr;
use std::path::PathBuf;
use tower::ServiceExt;
use wiremock::{Mock, MockServer, ResponseTemplate, matchers::method};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nfake";

async fn router(server: &MockServer, db: &TestDb, rate_limit: u32) -> Router {
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "image/png")
                .set_body_bytes(PNG),
        )
        .mount(server)
        .await;
    let config = Config {
        port: 0,
        database_url: DEFAULT_DATABASE_URL.to_string(),
        static_dir: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../static"),
        leptos_site_root: PathBuf::from("target/site"),
        robohash_base: server.uri(),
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
    };
    app(build_state(config, db.store()))
}

async fn send(router: &Router, request: Request<Body>) -> (StatusCode, HeaderMap, Vec<u8>) {
    let response = router.clone().oneshot(request).await.expect("response");
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    (status, headers, bytes.to_vec())
}

async fn session(router: &Router) -> String {
    let request = Request::builder()
        .method("GET")
        .uri("/")
        .body(Body::empty())
        .expect("request");
    let (status, headers, _) = send(router, request).await;
    assert_eq!(status, StatusCode::OK);
    headers
        .get(header::SET_COOKIE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .map(str::to_owned)
        .expect("session cookie")
}

async fn generate(router: &Router, cookie: &str, payload: &str) -> (StatusCode, String) {
    let body = format!(r#"{{"request":{payload}}}"#);
    let request = Request::builder()
        .method("POST")
        .uri("/__leptos/api/generate")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "*/*")
        .header(header::COOKIE, cookie)
        .body(Body::from(body))
        .expect("request");
    let (status, _, bytes) = send(router, request).await;
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

async fn generate_with_peer(
    router: &Router,
    cookie: &str,
    payload: &str,
    peer: SocketAddr,
) -> (StatusCode, String) {
    let body = format!(r#"{{"request":{payload}}}"#);
    let request = Request::builder()
        .method("POST")
        .uri("/__leptos/api/generate")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "*/*")
        .header(header::COOKIE, cookie)
        .extension(axum::extract::ConnectInfo(peer))
        .body(Body::from(body))
        .expect("request");
    let (status, _, bytes) = send(router, request).await;
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

#[tokio::test]
async fn the_server_function_stores_the_avatars_for_the_session() {
    let server = MockServer::start().await;
    let db = TestDb::new(Limits::default()).await;
    let router = router(&server, &db, 100).await;
    let cookie = session(&router).await;

    let (status, body) = generate(
        &router,
        &cookie,
        r#"{"count":2,"seed":"server-fn","set":"set1","background":"none","size":100,"ttl_days":1}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let avatars: Vec<avatar_leptos::AvatarView> = serde_json::from_str(&body).expect("avatar list");
    assert_eq!(avatars.len(), 2);
    assert_ne!(avatars[0].id, avatars[1].id);
    assert!(
        avatars.iter().all(|avatar| avatar.size == 100),
        "{avatars:?}"
    );

    let request = Request::builder()
        .method("GET")
        .uri("/")
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .expect("request");
    let (status, _, bytes) = send(&router, request).await;
    assert_eq!(status, StatusCode::OK);
    let html = String::from_utf8_lossy(&bytes);
    assert!(
        html.contains(&format!("/avatar/{}", avatars[0].id)),
        "{html}"
    );
    assert!(
        html.contains(&format!("/avatar/{}", avatars[1].id)),
        "{html}"
    );
}

#[tokio::test]
async fn the_server_function_charges_the_connection_peer_the_transport_reports() {
    let server = MockServer::start().await;
    let db = TestDb::new(Limits::default()).await;
    let router = router(&server, &db, 100).await;
    let cookie = session(&router).await;
    let peer = SocketAddr::from(([203, 0, 113, 9], 51234));

    let (status, body) = generate_with_peer(
        &router,
        &cookie,
        r#"{"count":1,"seed":"peer","set":"set1","background":"none","size":100,"ttl_days":1}"#,
        peer,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let avatars: Vec<avatar_leptos::AvatarView> = serde_json::from_str(&body).expect("avatar list");
    assert_eq!(avatars.len(), 1);
}

#[tokio::test]
async fn the_server_function_rejects_the_same_requests_as_the_json_endpoint() {
    let server = MockServer::start().await;
    let db = TestDb::new(Limits::default()).await;
    let router = router(&server, &db, 100).await;
    let cookie = session(&router).await;

    let (status, body) = generate(
        &router,
        &cookie,
        r#"{"count":0,"seed":null,"set":"set1","background":"none","size":100,"ttl_days":1}"#,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.contains("count must be between 1 and 50"), "{body}");

    let (status, body) = generate(
        &router,
        &cookie,
        r#"{"count":1,"seed":null,"set":"set9","background":"none","size":100,"ttl_days":1}"#,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test]
async fn the_server_function_charges_the_same_budget_as_the_json_endpoint() {
    let server = MockServer::start().await;
    let db = TestDb::new(Limits::default()).await;
    let router = router(&server, &db, 1).await;
    let cookie = session(&router).await;

    let payload =
        r#"{"count":1,"seed":"one","set":"set1","background":"none","size":100,"ttl_days":1}"#;
    let (first, body) = generate(&router, &cookie, payload).await;
    assert_eq!(first, StatusCode::OK, "{body}");
    let (second, body) = generate(&router, &cookie, payload).await;
    assert_eq!(second, StatusCode::TOO_MANY_REQUESTS, "{body}");
}

#[tokio::test]
async fn the_server_function_uses_a_reported_peer_for_its_rate_limit_bucket() {
    let server = MockServer::start().await;
    let db = TestDb::new(Limits::default()).await;
    let router = router(&server, &db, 1).await;
    let cookie = session(&router).await;
    let payload =
        r#"{"count":1,"seed":"one","set":"set1","background":"none","size":100,"ttl_days":1}"#;

    let (first, body) = generate_with_peer(
        &router,
        &cookie,
        payload,
        "127.0.0.1:12345".parse().unwrap(),
    )
    .await;
    assert_eq!(first, StatusCode::OK, "{body}");

    let (second, body) = generate(&router, &cookie, payload).await;
    assert_eq!(second, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn unknown_server_functions_are_not_served() {
    let server = MockServer::start().await;
    let db = TestDb::new(Limits::default()).await;
    let router = router(&server, &db, 100).await;
    let request = Request::builder()
        .method("POST")
        .uri("/__leptos/api/unknown")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from("{}"))
        .expect("request");
    let (status, _, bytes) = send(&router, request).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(String::from_utf8_lossy(&bytes).contains("Could not find a server function"));
}
