mod common;

use avatar_generator::{
    app, build_state, config::Config, config::DEFAULT_DATABASE_URL, models::MAX_TOTAL_AVATARS,
    models::MAX_TOTAL_BYTES,
};
use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Request, StatusCode, header};
use common::TestDb;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::net::SocketAddr;
use std::path::PathBuf;
use tower::ServiceExt;
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0xDE, 0xAD, 0xBE, 0xEF,
];

fn peer() -> ConnectInfo<SocketAddr> {
    ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 51234)))
}

fn settings(base_url: String) -> Config {
    Config {
        port: 0,
        database_url: DEFAULT_DATABASE_URL.to_string(),
        static_dir: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../static"),
        leptos_site_root: PathBuf::from("target/site"),
        robohash_base: base_url,
        default_ttl_days: 1,
        cleanup_interval_secs: 600,
        max_upstream_concurrency: 10,
        rate_limit_per_minute: 100,
        preview_limit_per_minute: 240,
        max_total_avatars: MAX_TOTAL_AVATARS,
        max_total_bytes: MAX_TOTAL_BYTES,
        archive_limit_per_minute: 10,
        archive_concurrency: 1,
        trusted_proxies: Vec::new(),
    }
}

async fn harness(server: &MockServer, adjust: impl FnOnce(&mut Config)) -> (Router, TestDb) {
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "image/png")
                .set_body_bytes(PNG),
        )
        .mount(server)
        .await;

    let mut config = settings(server.uri());
    adjust(&mut config);
    let db = TestDb::new(config.store_limits()).await;
    (app(build_state(config, db.store())), db)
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

fn get(uri: &str) -> Request<Body> {
    Request::builder()
        .method("GET")
        .uri(uri)
        .extension(peer())
        .body(Body::empty())
        .unwrap()
}

fn get_if_none_match(uri: &str, etag: &str) -> Request<Body> {
    Request::builder()
        .method("GET")
        .uri(uri)
        .extension(peer())
        .header(header::IF_NONE_MATCH, etag)
        .body(Body::empty())
        .unwrap()
}

fn post_json(uri: &str, body: &str) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .extension(peer())
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_owned()))
        .unwrap()
}

fn json_body(bytes: &[u8]) -> Value {
    serde_json::from_slice(bytes).expect("response is JSON")
}

fn expected_sha() -> String {
    hex::encode(Sha256::digest(PNG))
}

#[tokio::test]
async fn api_index_and_openapi_are_served() {
    let server = MockServer::start().await;
    let (router, _db) = harness(&server, |_| {}).await;

    let (status, _, bytes) = send(&router, get("/api/v1")).await;
    assert_eq!(status, StatusCode::OK);
    let index = json_body(&bytes);
    assert_eq!(index["name"], "avatar-generator");
    assert_eq!(index["version"], "v1");
    assert_eq!(index["openapi"], "/api/v1/openapi.json");
    assert_eq!(index["endpoints"].as_array().unwrap().len(), 3);

    let (status, headers, bytes) = send(&router, get("/api/v1/openapi.json")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        headers.get(header::CONTENT_TYPE).unwrap(),
        "application/json"
    );
    assert_eq!(
        headers.get(header::CACHE_CONTROL).unwrap(),
        "public, max-age=300"
    );
    let spec = json_body(&bytes);
    assert_eq!(spec["openapi"], "3.1.0");
    assert_eq!(spec["info"]["title"], "Avatar Generator API");
    assert_eq!(spec["info"]["version"], "1.0.0");
    for path in [
        "/api/v1",
        "/api/v1/openapi.json",
        "/api/v1/avatars/{seed}",
        "/api/v1/avatars/{seed}/metadata",
        "/api/v1/batches",
    ] {
        assert!(spec["paths"].get(path).is_some(), "missing path {path}");
    }

    let avatar_get = &spec["paths"]["/api/v1/avatars/{seed}"]["get"];
    let params = avatar_get["parameters"].as_array().unwrap();
    let names: Vec<&str> = params
        .iter()
        .filter_map(|parameter| parameter["name"].as_str())
        .collect();
    for name in ["seed", "set", "bg", "bgset", "background", "size"] {
        assert!(names.contains(&name), "missing parameter {name}");
    }
    assert_eq!(
        avatar_get["responses"]["200"]["content"]["image/png"]["schema"]["type"],
        "string"
    );
    assert!(
        avatar_get["responses"]["200"]["headers"]
            .get("ETag")
            .is_some()
    );
    assert!(
        avatar_get["responses"]["200"]["headers"]
            .get("X-Avatar-Sha256")
            .is_some()
    );
    assert!(avatar_get["responses"].get("304").is_some());
    assert!(avatar_get["responses"].get("429").is_some());

    let metadata_get = &spec["paths"]["/api/v1/avatars/{seed}/metadata"]["get"];
    assert_eq!(
        metadata_get["responses"]["200"]["content"]["application/json"]["schema"]["$ref"],
        "#/components/schemas/Metadata"
    );
    let batch_post = &spec["paths"]["/api/v1/batches"]["post"];
    assert_eq!(
        batch_post["requestBody"]["content"]["application/json"]["schema"]["$ref"],
        "#/components/schemas/BatchRequest"
    );
    assert_eq!(
        batch_post["responses"]["200"]["content"]["application/json"]["schema"]["$ref"],
        "#/components/schemas/BatchResponse"
    );
    assert_eq!(
        spec["paths"]["/api/v1"]["get"]["responses"]["200"]["content"]["application/json"]["schema"]
            ["$ref"],
        "#/components/schemas/ApiIndex"
    );
    for schema in [
        "ApiIndex",
        "ErrorBody",
        "Metadata",
        "BatchRequest",
        "BatchResponse",
        "BatchAvatar",
    ] {
        assert!(
            spec["components"]["schemas"].get(schema).is_some(),
            "missing schema {schema}"
        );
    }
}

#[tokio::test]
async fn avatar_renders_png_with_headers_and_conditional_etag() {
    let server = MockServer::start().await;
    let (router, _db) = harness(&server, |_| {}).await;
    let uri = "/api/v1/avatars/hello?set=set2&bg=bg1&size=200";

    let (status, headers, bytes) = send(&router, get(uri)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers.get(header::CONTENT_TYPE).unwrap(), "image/png");
    assert_eq!(
        headers.get(header::CACHE_CONTROL).unwrap(),
        "public, max-age=86400"
    );
    let sha = expected_sha();
    let etag = format!("\"{sha}\"");
    assert_eq!(headers.get(header::ETAG).unwrap(), etag.as_str());
    assert_eq!(headers.get("x-avatar-sha256").unwrap(), sha.as_str());
    assert_eq!(headers.get("x-avatar-set").unwrap(), "set2");
    assert_eq!(headers.get("x-avatar-background").unwrap(), "bg1");
    assert_eq!(headers.get("x-avatar-size").unwrap(), "200");
    assert_eq!(bytes, PNG);

    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    let upstream = &requests[0].url;
    assert_eq!(upstream.path(), "/hello");
    let query: Vec<_> = upstream.query_pairs().collect();
    assert!(query.contains(&("set".into(), "set2".into())));
    assert!(query.contains(&("size".into(), "200x200".into())));
    assert!(query.contains(&("bgset".into(), "bg1".into())));

    let (status, headers, bytes) = send(&router, get_if_none_match(uri, &etag)).await;
    assert_eq!(status, StatusCode::NOT_MODIFIED);
    assert_eq!(bytes, Vec::<u8>::new());
    assert_eq!(headers.get(header::ETAG).unwrap(), etag.as_str());
    assert_eq!(headers.get("x-avatar-sha256").unwrap(), sha.as_str());

    let weak = format!("W/{etag}");
    let (status, _, bytes) = send(&router, get_if_none_match(uri, &weak)).await;
    assert_eq!(status, StatusCode::NOT_MODIFIED);
    assert_eq!(bytes, Vec::<u8>::new());
    assert_eq!(
        server.received_requests().await.unwrap().len(),
        1,
        "cache hits and 304s must not call upstream"
    );
}

#[tokio::test]
async fn avatar_accepts_aliases_and_applies_defaults() {
    let server = MockServer::start().await;
    let (router, _db) = harness(&server, |_| {}).await;

    let (status, headers, bytes) = send(
        &router,
        get("/api/v1/avatars/hello?set=3&bgset=bg2&size=120X120&cachebust=1"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes, PNG);
    assert_eq!(headers.get("x-avatar-set").unwrap(), "set3");
    assert_eq!(headers.get("x-avatar-background").unwrap(), "bg2");
    assert_eq!(headers.get("x-avatar-size").unwrap(), "120");
    let requests = server.received_requests().await.unwrap();
    let query: Vec<_> = requests[0].url.query_pairs().collect();
    assert!(query.contains(&("set".into(), "set3".into())));
    assert!(query.contains(&("size".into(), "120x120".into())));
    assert!(query.contains(&("bgset".into(), "bg2".into())));

    let (status, headers, bytes) = send(&router, get("/api/v1/avatars/plain")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes, PNG);
    assert_eq!(headers.get("x-avatar-set").unwrap(), "set1");
    assert_eq!(headers.get("x-avatar-background").unwrap(), "none");
    assert_eq!(headers.get("x-avatar-size").unwrap(), "300");
    let requests = server.received_requests().await.unwrap();
    let query: Vec<_> = requests[1].url.query_pairs().collect();
    assert!(query.contains(&("set".into(), "set1".into())));
    assert!(query.contains(&("size".into(), "300x300".into())));
    assert!(!query.iter().any(|(key, _)| key == "bgset"));

    let (status, headers, _) = send(
        &router,
        get("/api/v1/avatars/hello?background=bg1&size=200x200"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers.get("x-avatar-background").unwrap(), "bg1");
}

#[tokio::test]
async fn metadata_reports_hash_size_and_canonical_url() {
    let server = MockServer::start().await;
    let (router, _db) = harness(&server, |_| {}).await;

    let (status, headers, bytes) = send(
        &router,
        get("/api/v1/avatars/hello%20world/metadata?set=set2&background=bg1&size=120"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        headers.get(header::CACHE_CONTROL).unwrap(),
        "public, max-age=86400"
    );
    let payload = json_body(&bytes);
    let sha = expected_sha();
    assert_eq!(payload["seed"], "hello world");
    assert_eq!(payload["set"], "set2");
    assert_eq!(payload["background"], "bg1");
    assert_eq!(payload["size"], 120);
    assert_eq!(payload["width"], 120);
    assert_eq!(payload["height"], 120);
    assert_eq!(payload["content_type"], "image/png");
    assert_eq!(payload["bytes"], PNG.len());
    assert_eq!(payload["sha256"], sha);
    assert_eq!(payload["etag"], format!("\"{sha}\""));
    assert_eq!(
        payload["url"],
        "/api/v1/avatars/hello%20world?set=set2&bg=bg1&size=120"
    );
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests[0].url.path(), "/hello%20world");
}

#[tokio::test]
async fn batch_generates_deterministic_avatars_and_reuses_cache() {
    let server = MockServer::start().await;
    let (router, _db) = harness(&server, |_| {}).await;

    let body = json!({
        "seed": "batch",
        "count": 3,
        "set": "set3",
        "background": "bg2",
        "size": 120
    })
    .to_string();
    let (status, _, bytes) = send(&router, post_json("/api/v1/batches", &body)).await;
    assert_eq!(status, StatusCode::OK);
    let payload = json_body(&bytes);
    assert_eq!(payload["base_seed"], "batch");
    assert_eq!(payload["count"], 3);
    assert_eq!(payload["set"], "set3");
    assert_eq!(payload["background"], "bg2");
    assert_eq!(payload["size"], 120);
    let avatars = payload["avatars"].as_array().unwrap();
    assert_eq!(avatars.len(), 3);
    let sha = expected_sha();
    for (index, avatar) in avatars.iter().enumerate() {
        let seed = avatar_generator::models::derive_seed("batch", u32::try_from(index).unwrap());
        assert_eq!(avatar["index"], index);
        assert_eq!(avatar["seed"], seed);
        assert_eq!(
            avatar["url"],
            format!("/api/v1/avatars/{seed}?set=set3&bg=bg2&size=120")
        );
        assert_eq!(
            avatar["metadata_url"],
            format!("/api/v1/avatars/{seed}/metadata?set=set3&bg=bg2&size=120")
        );
        assert_eq!(avatar["sha256"], sha);
        assert_eq!(avatar["etag"], format!("\"{sha}\""));
        assert_eq!(avatar["bytes"], PNG.len());
        assert_eq!(avatar["width"], 120);
        assert_eq!(avatar["height"], 120);
    }
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 3);
    let paths: Vec<_> = requests.iter().map(|request| request.url.path()).collect();
    for index in 0..3 {
        let derived = avatar_generator::models::derive_seed("batch", index);
        assert!(paths.contains(&format!("/{derived}").as_str()));
    }

    let (status, _, bytes) = send(&router, post_json("/api/v1/batches", &body)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_body(&bytes), payload);
    assert_eq!(
        server.received_requests().await.unwrap().len(),
        3,
        "repeat batch is served from cache"
    );
}

#[tokio::test]
async fn batch_accepts_defaults_string_sizes_and_aliases() {
    let server = MockServer::start().await;
    let (router, _db) = harness(&server, |_| {}).await;

    let (status, _, bytes) = send(&router, post_json("/api/v1/batches", "{}")).await;
    assert_eq!(status, StatusCode::OK);
    let payload = json_body(&bytes);
    let base_seed = payload["base_seed"].as_str().unwrap();
    assert_ne!(base_seed, "");
    assert_eq!(payload["count"], 1);
    assert_eq!(payload["set"], "set1");
    assert_eq!(payload["background"], "none");
    assert_eq!(payload["size"], 300);
    assert_eq!(
        payload["avatars"][0]["seed"],
        avatar_generator::models::derive_seed(base_seed, 0)
    );
    assert_eq!(payload["avatars"][0]["width"], 300);

    let body = json!({
        "seed": "  spaced  ",
        "count": 2,
        "set": "5",
        "bg": "bg1",
        "size": "150X150"
    })
    .to_string();
    let (status, _, bytes) = send(&router, post_json("/api/v1/batches", &body)).await;
    assert_eq!(status, StatusCode::OK);
    let payload = json_body(&bytes);
    assert_eq!(payload["base_seed"], "spaced");
    assert_eq!(payload["count"], 2);
    assert_eq!(payload["set"], "set5");
    assert_eq!(payload["background"], "bg1");
    assert_eq!(payload["size"], 150);
    assert_eq!(payload["avatars"][1]["index"], 1);
}

#[tokio::test]
async fn batch_validation_errors_return_json_codes() {
    let server = MockServer::start().await;
    let (router, _db) = harness(&server, |_| {}).await;

    let long_seed = "x".repeat(129);
    let cases = [
        (json!({"count": 0}).to_string(), "invalid_count"),
        (json!({"count": 51}).to_string(), "invalid_count"),
        (json!({"set": "set9"}).to_string(), "invalid_set"),
        (
            json!({"background": "rainbow"}).to_string(),
            "invalid_background",
        ),
        (json!({"size": 15}).to_string(), "invalid_size"),
        (json!({"size": 2048}).to_string(), "invalid_size"),
        (json!({"size": "100x200"}).to_string(), "invalid_size"),
        (json!({"size": "abc"}).to_string(), "invalid_size"),
        (json!({"size": "100x"}).to_string(), "invalid_size"),
        (json!({"seed": long_seed}).to_string(), "invalid_seed"),
        ("{".to_string(), "invalid_body"),
    ];
    for (body, code) in cases {
        let (status, headers, bytes) = send(&router, post_json("/api/v1/batches", &body)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "body: {body}");
        assert_eq!(
            headers.get(header::CONTENT_TYPE).unwrap(),
            "application/json"
        );
        let payload = json_body(&bytes);
        assert_eq!(payload["code"], code, "body: {body}");
        assert!(
            payload["error"]
                .as_str()
                .is_some_and(|text| !text.is_empty())
        );
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn query_validation_errors_return_json_codes() {
    let server = MockServer::start().await;
    let (router, _db) = harness(&server, |_| {}).await;

    let long_seed = "x".repeat(129);
    let cases = [
        (
            "/api/v1/avatars/%20".to_string(),
            "invalid_seed".to_string(),
        ),
        (
            format!("/api/v1/avatars/{long_seed}"),
            "invalid_seed".to_string(),
        ),
        (
            "/api/v1/avatars/hello?set=set9".to_string(),
            "invalid_set".to_string(),
        ),
        (
            "/api/v1/avatars/hello?bg=rainbow".to_string(),
            "invalid_background".to_string(),
        ),
        (
            "/api/v1/avatars/hello?size=abc".to_string(),
            "invalid_size".to_string(),
        ),
        (
            "/api/v1/avatars/hello?size=100x200".to_string(),
            "invalid_size".to_string(),
        ),
        (
            "/api/v1/avatars/hello?size=15".to_string(),
            "invalid_size".to_string(),
        ),
        (
            "/api/v1/avatars/hello?size=2048".to_string(),
            "invalid_size".to_string(),
        ),
        (
            "/api/v1/avatars/hello/metadata?size=100x200".to_string(),
            "invalid_size".to_string(),
        ),
    ];
    for (uri, code) in cases {
        let (status, _, bytes) = send(&router, get(&uri)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "uri: {uri}");
        let payload = json_body(&bytes);
        assert_eq!(payload["code"], code, "uri: {uri}");
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn rate_limit_uses_batch_units_and_sets_retry_after() {
    let server = MockServer::start().await;
    let (router, _db) = harness(&server, |config| {
        config.preview_limit_per_minute = 1;
    })
    .await;

    let body = json!({"seed": "limited", "count": 2}).to_string();
    let (status, headers, bytes) = send(&router, post_json("/api/v1/batches", &body)).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(headers.get(header::RETRY_AFTER).unwrap(), "60");
    let payload = json_body(&bytes);
    assert_eq!(payload["code"], "rate_limited");
    assert!(server.received_requests().await.unwrap().is_empty());

    let (status, _, _) = send(&router, get("/api/v1/avatars/limited")).await;
    assert_eq!(status, StatusCode::OK);
    let (status, headers, bytes) = send(&router, get("/api/v1/avatars/limited")).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(headers.get(header::RETRY_AFTER).unwrap(), "60");
    assert_eq!(json_body(&bytes)["code"], "rate_limited");
    assert_eq!(
        server.received_requests().await.unwrap().len(),
        1,
        "rate limiting happens before cache"
    );
}

#[tokio::test]
async fn renderer_failures_map_to_json_errors() {
    let server = MockServer::start().await;
    let (router, _db) = harness(&server, |config| {
        config.robohash_base = "not a url".to_string();
    })
    .await;
    let (status, _, bytes) = send(&router, get("/api/v1/avatars/hello")).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(json_body(&bytes)["code"], "renderer_misconfigured");

    let failing = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&failing)
        .await;
    let db = TestDb::new(settings(failing.uri()).store_limits()).await;
    let router = app(build_state(settings(failing.uri()), db.store()));
    let (status, _, bytes) = send(&router, get("/api/v1/avatars/hello")).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert_eq!(json_body(&bytes)["code"], "renderer_unavailable");
    let (status, _, bytes) = send(&router, post_json("/api/v1/batches", r#"{"count":1}"#)).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert_eq!(json_body(&bytes)["code"], "renderer_unavailable");

    let db = TestDb::new(settings("http://127.0.0.1:9".to_string()).store_limits()).await;
    let state = build_state(settings("http://127.0.0.1:9".to_string()), db.store());
    state.semaphore.close();
    let router = app(state);
    let (status, _, bytes) = send(&router, get("/api/v1/avatars/hello")).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(json_body(&bytes)["code"], "renderer_busy");
}

#[tokio::test]
async fn head_returns_headers_without_body() {
    let server = MockServer::start().await;
    let (router, _db) = harness(&server, |_| {}).await;
    let request = Request::builder()
        .method("HEAD")
        .uri("/api/v1/avatars/hello")
        .extension(peer())
        .body(Body::empty())
        .unwrap();
    let (status, headers, bytes) = send(&router, request).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers.get(header::CONTENT_TYPE).unwrap(), "image/png");
    assert_eq!(bytes, Vec::<u8>::new());
}
