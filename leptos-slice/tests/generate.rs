//! The index form's server function: it resolves the installed generator and
//! forwards the request, and it refuses to run without one.

use std::sync::Arc;

use avatar_leptos::{
    generate_avatar, serve_server_fn, AvatarGenerator, AvatarView, GenerateFailure, GenerateFuture,
    GenerateRequest, GeneratorHandle,
};
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::routing::post;
use axum::Router;
use http_body_util::BodyExt;
use leptos::prelude::{provide_context, Owner};
use tower::ServiceExt;

const AVATAR: &str = r#"{"id":"0190f6f4-0000-7000-8000-000000000001","seed":"seed","seed_short":"seed","set":"set1","background":"none","size":100,"expires_at":"2026-01-02T03:04:05Z"}"#;

struct Stub {
    fail: bool,
}

impl Stub {
    fn view() -> AvatarView {
        serde_json::from_str(AVATAR).expect("avatar view")
    }
}

impl AvatarGenerator for Stub {
    fn generate(
        &self,
        request: GenerateRequest,
        parts: axum::http::request::Parts,
    ) -> GenerateFuture {
        let fail = self.fail;
        Box::pin(async move {
            // The slice forwards the incoming request untouched: the cookie is
            // the application's session and the header must survive.
            assert_eq!(
                parts
                    .headers
                    .get("cookie")
                    .and_then(|value| value.to_str().ok()),
                Some("avatar_session_id=abc")
            );
            assert_eq!(request.count, 1);
            if fail {
                return Err(GenerateFailure {
                    status: 400,
                    message: "count must be between 1 and 50".to_owned(),
                });
            }
            Ok(vec![Stub::view()])
        })
    }
}

fn router(generator: GeneratorHandle) -> Router {
    Router::new().route(
        "/__leptos/api/{*fn_name}",
        post(move |request: axum::extract::Request| {
            let generator = generator.clone();
            async move { serve_server_fn(generator, request).await }
        }),
    )
}

async fn call(router: Router) -> (StatusCode, String) {
    let body = r#"{"request":{"count":1,"seed":null,"set":"set1","background":"none","size":100,"ttl_days":1}}"#;
    let request = Request::builder()
        .method("POST")
        .uri("/__leptos/api/generate")
        .header("content-type", "application/json")
        .header("cookie", "avatar_session_id=abc")
        .body(Body::from(body))
        .expect("request");
    let response = router.oneshot(request).await.expect("response");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

#[tokio::test]
async fn the_server_function_forwards_the_request_to_the_installed_generator() {
    let generator: GeneratorHandle = Arc::new(Stub { fail: false });
    let (status, body) = call(router(generator)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let avatars: Vec<AvatarView> = serde_json::from_str(&body).expect("avatar list");
    assert_eq!(avatars.len(), 1);
    assert_eq!(avatars[0].id, "0190f6f4-0000-7000-8000-000000000001");
}

#[tokio::test]
async fn the_server_function_keeps_the_failure_status_and_message() {
    let generator: GeneratorHandle = Arc::new(Stub { fail: true });
    let (status, body) = call(router(generator)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.contains("count must be between 1 and 50"), "{body}");
}

fn request_parts() -> axum::http::request::Parts {
    Request::builder().body(()).expect("request").into_parts().0
}

fn sample_request() -> GenerateRequest {
    GenerateRequest {
        count: 1,
        seed: None,
        set: "set1".to_owned(),
        background: "none".to_owned(),
        size: 100,
        ttl_days: Some(1),
    }
}

fn inline(provide: impl FnOnce()) -> Result<Vec<AvatarView>, GenerateFailure> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("runtime");
    let owner = Owner::new();
    let result = owner.with(|| {
        runtime.block_on(async {
            provide();
            generate_avatar(sample_request()).await
        })
    });
    owner.cleanup();
    result
}

#[test]
fn the_server_function_refuses_a_runtime_without_a_generator() {
    let failure = inline(|| {
        provide_context(request_parts());
    })
    .expect_err("no generator installed");
    assert_eq!(failure.status, 503);
    assert!(failure.message.contains("not available"), "{failure}");
}

#[test]
fn the_server_function_refuses_a_request_without_parts() {
    let generator: GeneratorHandle = Arc::new(Stub { fail: false });
    let failure = inline(|| {
        provide_context(generator);
    })
    .expect_err("no request parts");
    assert_eq!(failure.status, 500);
    assert!(
        failure.message.contains("request context missing"),
        "{failure}"
    );
}
