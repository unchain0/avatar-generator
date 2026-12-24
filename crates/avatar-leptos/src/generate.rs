//! Server function for avatar generation.
//!
//! The form on the index page calls [`generate_avatar`]; the store, the
//! upstream client and the quotas stay in the application crate, which
//! installs an [`AvatarGenerator`] in the request context. The slice therefore
//! owns the transport and the application owns the one implementation of the
//! rule.

use std::future::Future;
use std::pin::Pin;

use leptos::prelude::*;
use serde::{Deserialize, Serialize};

use crate::index::AvatarView;

/// What the form asks the server to generate.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GenerateRequest {
    pub count: u32,
    pub seed: Option<String>,
    pub set: String,
    pub background: String,
    pub size: u32,
    pub ttl_days: Option<u32>,
}

/// Failure as the page shows it: the message the application would return in
/// the JSON `{"error": "..."}` body, without leaking transport details.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GenerateFailure {
    /// The HTTP status the JSON endpoint would answer with.
    pub status: u16,
    pub message: String,
}

impl std::fmt::Display for GenerateFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for GenerateFailure {}

/// The transport carries the failure the same way on both sides.
#[cfg(any(feature = "ssr", feature = "hydrate"))]
impl server_fn::error::FromServerFnError for GenerateFailure {
    type Encoder = server_fn::codec::JsonEncoding;

    fn from_server_fn_error(value: server_fn::error::ServerFnErrorErr) -> Self {
        Self {
            status: 500,
            message: value.to_string(),
        }
    }
}

/// Result of one generation, boxed so the trait stays object safe.
pub type GenerateFuture =
    Pin<Box<dyn Future<Output = Result<Vec<AvatarView>, GenerateFailure>> + Send>>;

/// One generation run, installed in the request context by the application.
#[cfg(feature = "server")]
pub trait AvatarGenerator: Send + Sync + 'static {
    /// Generates and stores the avatars for one request.
    ///
    /// `parts` carries the incoming request: the session cookie, the forwarded
    /// address and the peer the transport reported.
    fn generate(
        &self,
        request: GenerateRequest,
        parts: axum::http::request::Parts,
    ) -> GenerateFuture;
}

/// Handle the application installs in the request context.
#[cfg(feature = "server")]
pub type GeneratorHandle = std::sync::Arc<dyn AvatarGenerator>;

/// Generates avatars for the index form.
///
/// The function only resolves the installed generator and forwards the call:
/// validation, quotas, the upstream fetch and the store are the application's
/// `generate` core, shared with `POST /generate`.
#[server(
    name = GenerateAvatar,
    prefix = "/__leptos/api",
    endpoint = "generate",
    input = server_fn::codec::Json
)]
pub async fn generate_avatar(request: GenerateRequest) -> Result<Vec<AvatarView>, GenerateFailure> {
    let generator = use_context::<GeneratorHandle>().ok_or_else(|| GenerateFailure {
        status: 503,
        message: "avatar generation is not available in this runtime".to_owned(),
    })?;
    let parts = use_context::<axum::http::request::Parts>().ok_or_else(|| GenerateFailure {
        status: 500,
        message: "request context missing".to_owned(),
    })?;
    let result = generator.generate(request, parts).await;
    #[cfg(feature = "server")]
    if let Err(failure) = &result {
        // The JSON endpoint answers with the reported status; the server
        // function needs to say the same thing over its own transport.
        let response = use_context::<leptos_axum::ResponseOptions>()
            .zip(axum::http::StatusCode::from_u16(failure.status).ok());
        let _ = response.inspect(|(options, status)| options.set_status(*status));
    }
    result
}

/// Serves the registered server functions and installs the generator for the
/// request, so the server function can reach the application's implementation.
#[cfg(feature = "server")]
pub async fn serve_server_fn(
    generator: GeneratorHandle,
    request: axum::extract::Request,
) -> axum::response::Response {
    use axum::response::IntoResponse;

    leptos_axum::handle_server_fns_with_context(
        move || leptos::prelude::provide_context(generator.clone()),
        request,
    )
    .await
    .into_response()
}

#[cfg(all(test, feature = "ssr"))]
mod tests {
    use super::*;

    #[test]
    fn the_failure_keeps_the_message_and_the_status() {
        let failure = GenerateFailure {
            status: 400,
            message: "count must be between 1 and 50".to_owned(),
        };
        assert_eq!(failure.to_string(), "count must be between 1 and 50");

        let mapped = <GenerateFailure as server_fn::error::FromServerFnError>::from_server_fn_error(
            server_fn::error::ServerFnErrorErr::ServerError("boom".to_owned()),
        );
        assert_eq!(mapped.status, 500);
        assert!(mapped.message.contains("boom"), "{mapped}");
    }
}
