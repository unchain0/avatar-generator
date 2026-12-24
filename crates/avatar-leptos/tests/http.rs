//! HTTP contract of the slice: `cargo leptos build` plus routes with stable text.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use tower::ServiceExt;

fn closing_tag(lower: &str) -> Option<&'static str> {
    if lower.starts_with("<script") {
        Some("</script>")
    } else if lower.starts_with("<style") {
        Some("</style>")
    } else {
        None
    }
}

fn skip_markup(after: &str) -> Option<&str> {
    let lower = after.to_ascii_lowercase();
    closing_tag(&lower).map_or_else(
        || after.find('>').map(|end| &after[end + 1..]),
        |closing| lower.find(closing).map(|end| &after[end + closing.len()..]),
    )
}

fn strip_tags(html: &str) -> String {
    let mut text = String::new();
    let mut rest = html;
    while let Some(index) = rest.find('<') {
        text.push_str(&rest[..index]);
        text.push(' ');
        let after = &rest[index..];
        let Some(next) = skip_markup(after) else {
            return text;
        };
        rest = next;
    }
    text.push_str(rest);
    text
}

fn normalize(html: &str) -> String {
    strip_tags(html)
        .replace("&nbsp;", " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

async fn get(uri: &str) -> (StatusCode, String) {
    let request = Request::builder()
        .method("GET")
        .uri(uri)
        .body(Body::empty())
        .expect("request");
    let response = avatar_leptos::routes()
        .oneshot(request)
        .await
        .expect("response");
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
async fn healthz_answers_ok() {
    let (status, body) = get("/healthz").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "ok");
}

#[tokio::test]
async fn leptos_page_matches_expected_text() {
    let (status, html) = get("/__leptos").await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.starts_with("<!DOCTYPE html>"), "{html}");
    assert_eq!(
        normalize(&html),
        "Avatar · Leptos Avatar generator Fatia 0: página estática renderizada por Leptos SSR."
    );
}
