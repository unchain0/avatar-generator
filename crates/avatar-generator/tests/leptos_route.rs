//! Migration slice 0: the Leptos page is served by the app router at `/__leptos`.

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
use std::path::PathBuf;
use tower::ServiceExt;

const LEPTOS_PAGE: &str = concat!(
    "<!DOCTYPE html><html lang=\"pt-BR\"><head><meta charset=\"utf-8\">",
    "<title>Avatar · Leptos</title></head><body><main>",
    "<h1>Avatar generator</h1>",
    "<p>Fatia 0: página estática renderizada por Leptos SSR.</p>",
    "</main></body></html>"
);

fn router(db: &TestDb) -> Router {
    let config = Config {
        port: 0,
        database_url: DEFAULT_DATABASE_URL.to_string(),
        static_dir: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../static"),
        leptos_site_root: PathBuf::from("target/site"),
        robohash_base: "https://robohash.org".to_string(),
        default_ttl_days: 1,
        cleanup_interval_secs: 600,
        max_upstream_concurrency: 10,
        rate_limit_per_minute: 100,
        preview_limit_per_minute: 240,
        max_total_avatars: avatar_generator::models::MAX_TOTAL_AVATARS,
        max_total_bytes: avatar_generator::models::MAX_TOTAL_BYTES,
        archive_limit_per_minute: 10,
        archive_concurrency: 1,
        trusted_proxies: Vec::new(),
    };
    app(build_state(config, db.store()))
}

async fn get(uri: &str, db: &TestDb) -> (StatusCode, HeaderMap, String) {
    let request = Request::builder()
        .method("GET")
        .uri(uri)
        .body(Body::empty())
        .expect("request");
    let response = router(db).oneshot(request).await.expect("response");
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    (
        status,
        headers,
        String::from_utf8_lossy(&bytes).into_owned(),
    )
}

#[tokio::test]
async fn leptos_page_is_served_by_the_app() {
    let db = TestDb::new(Limits::default()).await;
    let (status, headers, html) = get("/__leptos", &db).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        headers
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
        Some("text/html; charset=utf-8")
    );
    assert_eq!(html, LEPTOS_PAGE);
}

#[tokio::test]
async fn healthz_stays_ok_with_the_leptos_route_mounted() {
    let db = TestDb::new(Limits::default()).await;
    let (status, _, body) = get("/healthz", &db).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "ok");
}
