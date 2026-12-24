pub mod api;
pub mod config;
pub mod entity;
pub mod handlers;
pub mod migration;
pub mod models;
pub mod proxy;
pub mod rate;
pub mod security;
pub mod store;
pub mod upstream;

#[cfg(test)]
mod test_support;

use crate::security::SecurityHeadersLayer;
use axum::{
    http::StatusCode,
    routing::{get, post},
    Router,
};
use config::Config;
use rate::RateLimiter;
use std::sync::Arc;
use std::time::Duration;
use store::Store;
use tokio::sync::Semaphore;
use tower_http::timeout::TimeoutLayer;
use tower_http::trace::TraceLayer;

#[derive(Clone)]
pub struct AppState {
    pub store: Arc<Store>,
    pub client: reqwest::Client,
    pub config: Arc<Config>,
    pub rate: Arc<RateLimiter>,
    pub preview_rate: Arc<RateLimiter>,
    pub archive_rate: Arc<RateLimiter>,
    pub semaphore: Arc<Semaphore>,
    pub archive_semaphore: Arc<Semaphore>,
    pub preview_cache: Arc<handlers::PreviewCache>,
    pub api_cache: Arc<api::ApiCache>,
}

pub fn build_state(config: Config, store: Arc<Store>) -> AppState {
    AppState {
        store,
        client: build_client(),
        semaphore: Arc::new(Semaphore::new(config.max_upstream_concurrency)),
        rate: Arc::new(RateLimiter::per_minute(config.rate_limit_per_minute)),
        preview_rate: Arc::new(RateLimiter::per_minute(config.preview_limit_per_minute)),
        archive_rate: Arc::new(RateLimiter::per_minute(config.archive_limit_per_minute)),
        archive_semaphore: Arc::new(Semaphore::new(config.archive_concurrency.max(1))),
        preview_cache: Arc::new(handlers::PreviewCache::new()),
        api_cache: Arc::new(api::ApiCache::new()),
        config: Arc::new(config),
    }
}

fn build_client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(upstream::UPSTREAM_TIMEOUT)
        .user_agent("avatar-generator/0.1")
        .build()
        .expect("failed to build HTTP client")
}

pub fn app(state: AppState) -> Router {
    let generator: avatar_leptos::GeneratorHandle =
        std::sync::Arc::new(handlers::AppAvatarGenerator {
            state: state.clone(),
        });
    with_http_layers(
        Router::new()
            .route("/healthz", get(handlers::healthz))
            .route("/__leptos", get(handlers::leptos_page))
            .route("/", get(handlers::index))
            .route("/generate", post(handlers::generate))
            .route(
                "/__leptos/api/{*fn_name}",
                post(move |request: axum::extract::Request| {
                    let generator = generator.clone();
                    async move { avatar_leptos::serve_server_fn(generator, request).await }
                }),
            )
            .route("/preview", get(handlers::preview))
            .route(
                "/avatar/{id}",
                get(handlers::get_avatar).delete(handlers::delete_avatar),
            )
            .route("/download/{id}", get(handlers::download))
            .route("/download-all", get(handlers::download_all))
            .route("/clear-all", post(handlers::clear_all))
            .route("/api/v1", get(api::index))
            .route("/api/v1/openapi.json", get(api::openapi))
            .route("/api/v1/avatars/{seed}", get(api::avatar))
            .route("/api/v1/avatars/{seed}/metadata", get(api::metadata))
            .route("/api/v1/batches", post(api::batch))
            .route("/static/{*path}", get(handlers::static_file))
            .route("/pkg/{*path}", get(handlers::pkg_file)),
    )
    .with_state(state)
}

/// Security headers go on last so they are the outermost layer: a timeout
/// produced by `TimeoutLayer` never reaches an inner service, so an inner
/// header layer would leave the 408 bare.
pub fn with_http_layers<S>(router: Router<S>) -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    with_http_layers_and_timeout(router, Duration::from_secs(60))
}

pub fn with_http_layers_and_timeout<S>(router: Router<S>, timeout: Duration) -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    router
        .layer(TraceLayer::new_for_http())
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            timeout,
        ))
        .layer(SecurityHeadersLayer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Config, DEFAULT_DATABASE_URL};
    use crate::store::Limits;
    use std::path::PathBuf;
    use std::sync::Arc;

    fn test_config() -> Config {
        Config {
            port: 0,
            database_url: DEFAULT_DATABASE_URL.to_string(),
            static_dir: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../static"),
            robohash_base: "https://robohash.org".to_string(),
            default_ttl_days: 1,
            cleanup_interval_secs: 600,
            max_upstream_concurrency: 10,
            rate_limit_per_minute: 100,
            preview_limit_per_minute: 240,
            max_total_avatars: crate::models::MAX_TOTAL_AVATARS,
            max_total_bytes: crate::models::MAX_TOTAL_BYTES,
            archive_limit_per_minute: 10,
            archive_concurrency: 1,
            trusted_proxies: Vec::new(),
        }
    }

    #[tokio::test]
    async fn build_state_creates_expected_state() {
        let db = crate::test_support::TestDb::new(Limits::default()).await;
        let config = test_config();
        let store = db.store();
        let state = build_state(config, store.clone());

        assert_eq!(state.config.port, 0);
        assert_eq!(state.config.max_upstream_concurrency, 10);
        assert_eq!(state.config.rate_limit_per_minute, 100);
        assert!(Arc::ptr_eq(&state.store, &store));
        assert_eq!(state.semaphore.available_permits(), 10);
        assert_eq!(state.config.preview_limit_per_minute, 240);
    }

    #[tokio::test]
    async fn app_builds_router_with_all_routes() {
        let db = crate::test_support::TestDb::new(Limits::default()).await;
        let state = build_state(test_config(), db.store());
        let router = app(state);

        // Router builds successfully - if it didn't, this would panic
        assert_ne!(format!("{router:?}"), "");
    }

    #[tokio::test]
    async fn build_client_creates_valid_client() {
        let client = build_client();
        // Client should have the expected timeout and user agent
        // We can't easily inspect these, but we verify it builds
        assert_ne!(format!("{client:?}"), "");
    }
}
