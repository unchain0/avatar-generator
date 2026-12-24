//! The cargo-leptos bundle is optional: `/pkg` serves it with the right
//! content types, and a missing bundle is a 404 so the SSR page still works.

mod common;

use avatar_generator::{
    app, build_state, config::Config, config::DEFAULT_DATABASE_URL, store::Limits,
};
use axum::{
    body::Body,
    http::{HeaderMap, Request, StatusCode, header},
};
use common::TestDb;
use http_body_util::BodyExt;
use std::path::{Path, PathBuf};
use tempfile::TempDir;
use tower::ServiceExt;

fn config(site_root: PathBuf) -> Config {
    Config {
        port: 0,
        database_url: DEFAULT_DATABASE_URL.to_string(),
        static_dir: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../static"),
        leptos_site_root: site_root,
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
    }
}

fn router(db: &TestDb, site_root: PathBuf) -> axum::Router {
    app(build_state(config(site_root), db.store()))
}

async fn get(router: &axum::Router, uri: &str) -> (StatusCode, HeaderMap, Vec<u8>) {
    let request = Request::builder()
        .method("GET")
        .uri(uri)
        .body(Body::empty())
        .expect("request");
    let response = router.clone().oneshot(request).await.expect("response");
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes()
        .to_vec();
    (status, headers, bytes)
}

fn chmod(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    let mut permissions = std::fs::metadata(path).unwrap().permissions();
    permissions.set_mode(mode);
    std::fs::set_permissions(path, permissions).unwrap();
}

#[tokio::test]
async fn pkg_serves_the_bundle_and_misses_are_not_found() {
    let db = TestDb::new(Limits::default()).await;
    let site = TempDir::new().unwrap();
    let pkg = site.path().join("pkg");
    std::fs::create_dir(&pkg).unwrap();
    std::fs::write(pkg.join("avatar-leptos.js"), b"console.log(1)").unwrap();
    std::fs::write(pkg.join("avatar-leptos.wasm"), b"\0asm").unwrap();
    std::fs::write(pkg.join("style.css"), b"body{}").unwrap();
    std::fs::write(pkg.join("data.bin"), b"\x01\x02").unwrap();
    std::fs::write(pkg.join("locked.js"), b"x").unwrap();
    chmod(&pkg.join("locked.js"), 0o000);
    std::fs::create_dir(pkg.join("folder")).unwrap();

    let app = router(&db, site.path().to_path_buf());

    let (status, headers, body) = get(&app, "/pkg/avatar-leptos.js").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        headers.get(header::CONTENT_TYPE).unwrap(),
        "text/javascript"
    );
    assert_eq!(body, b"console.log(1)");

    let (status, headers, _) = get(&app, "/pkg/avatar-leptos.wasm").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        headers.get(header::CONTENT_TYPE).unwrap(),
        "application/wasm"
    );

    let (status, headers, _) = get(&app, "/pkg/style.css").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers.get(header::CONTENT_TYPE).unwrap(), "text/css");

    let (status, headers, _) = get(&app, "/pkg/data.bin").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        headers.get(header::CONTENT_TYPE).unwrap(),
        "application/octet-stream"
    );

    let (status, _, _) = get(&app, "/pkg/missing.js").await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _, _) = get(&app, "/pkg/folder").await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _, _) = get(&app, "/pkg/locked.js").await;
    chmod(&pkg.join("locked.js"), 0o644);
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);

    let app = router(&db, site.path().join("absent"));
    let (status, _, _) = get(&app, "/pkg/avatar-leptos.js").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
