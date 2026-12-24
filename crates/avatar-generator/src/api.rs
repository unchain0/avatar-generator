//! Public versioned API over `RoboHash`.

use crate::AppState;
use crate::models::{
    AvatarOptions, Background, MAX_COUNT, MAX_SEED_LEN, MIN_COUNT, PREVIEW_DEFAULT_SIZE, RoboSet,
    derive_seed, random_base_seed, validate_preview_size,
};
use crate::upstream::{avatar_url, fetch_avatar};
use axum::{
    Json, Router,
    body::Body,
    extract::{ConnectInfo, Path as AxumPath, RawQuery, State, rejection::JsonRejection},
    http::{
        HeaderMap, HeaderValue, StatusCode,
        header::{CACHE_CONTROL, CONTENT_TYPE, ETAG, IF_NONE_MATCH, RETRY_AFTER},
    },
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tracing::{error, warn};
use utoipa::{OpenApi, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};

const API_CACHE_CONTROL: &str = "public, max-age=86400";
const API_CACHE_TTL: Duration = Duration::from_secs(3600);
const API_CACHE_CAPACITY: usize = 256;
const RETRY_AFTER_SECONDS: &str = "60";

type CacheKey = (String, String, String, u32);

#[derive(Clone)]
struct CachedAvatar {
    bytes: Vec<u8>,
    sha256: String,
    etag: String,
}

struct CacheEntry {
    created: Instant,
    avatar: CachedAvatar,
}

/// Bounded in-process cache for public API renders.
pub struct ApiCache {
    entries: Mutex<HashMap<CacheKey, CacheEntry>>,
}

impl Default for ApiCache {
    fn default() -> Self {
        Self::new()
    }
}

impl ApiCache {
    #[must_use]
    pub fn new() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
        }
    }

    fn get(&self, key: &CacheKey) -> Option<CachedAvatar> {
        let entries = self.entries.lock().ok()?;
        let (_, entry) = entries.get_key_value(key)?;
        let result = (entry.created.elapsed() < API_CACHE_TTL).then(|| entry.avatar.clone());
        drop(entries);
        result
    }

    fn put(&self, key: CacheKey, avatar: CachedAvatar) {
        let Ok(mut entries) = self.entries.lock() else {
            return;
        };
        entries.retain(|_, entry| entry.created.elapsed() < API_CACHE_TTL);
        if entries.len() >= API_CACHE_CAPACITY {
            entries.clear();
        }
        entries.insert(
            key,
            CacheEntry {
                created: Instant::now(),
                avatar,
            },
        );
    }
}

/// A public API failure rendered as a JSON error with a stable code.
#[derive(Debug)]
pub enum ApiError {
    Invalid { code: &'static str, message: String },
    RateLimited,
    RendererBusy,
    Misconfigured,
    Unavailable,
}

#[derive(Debug, Serialize, ToSchema)]
struct ErrorBody {
    error: String,
    code: String,
}

impl ApiError {
    fn invalid(code: &'static str, message: impl Into<String>) -> Self {
        Self::Invalid {
            code,
            message: message.into(),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code, message) = match self {
            Self::Invalid { code, message } => (StatusCode::BAD_REQUEST, code, message),
            Self::RateLimited => (
                StatusCode::TOO_MANY_REQUESTS,
                "rate_limited",
                "rate limit exceeded".to_string(),
            ),
            Self::RendererBusy => (
                StatusCode::SERVICE_UNAVAILABLE,
                "renderer_busy",
                "avatar renderer is busy".to_string(),
            ),
            Self::Misconfigured => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "renderer_misconfigured",
                "avatar renderer misconfigured".to_string(),
            ),
            Self::Unavailable => (
                StatusCode::BAD_GATEWAY,
                "renderer_unavailable",
                "avatar renderer unavailable".to_string(),
            ),
        };
        let mut response = (
            status,
            Json(ErrorBody {
                error: message,
                code: code.to_string(),
            }),
        )
            .into_response();
        if status == StatusCode::TOO_MANY_REQUESTS {
            response
                .headers_mut()
                .insert(RETRY_AFTER, HeaderValue::from_static(RETRY_AFTER_SECONDS));
        }
        response
    }
}

#[derive(Debug, Clone, Copy)]
struct ParsedQuery {
    set: RoboSet,
    background: Background,
    size: u32,
}

fn parse_set(value: Option<&str>) -> Result<RoboSet, ApiError> {
    value.map_or(Ok(RoboSet::Set1), |value| {
        RoboSet::parse(value.trim())
            .map_err(|error| ApiError::invalid("invalid_set", error.to_string()))
    })
}

fn parse_background(value: Option<&str>) -> Result<Background, ApiError> {
    value.map_or(Ok(Background::None), |value| {
        Background::parse(value.trim())
            .map_err(|error| ApiError::invalid("invalid_background", error.to_string()))
    })
}

fn validate_size(size: u32) -> Result<u32, ApiError> {
    validate_preview_size(size)
        .map_err(|error| ApiError::invalid("invalid_size", error.to_string()))
}

fn parse_size_text(value: &str) -> Result<u32, ApiError> {
    let value = value.trim();
    let (width, height) = value
        .split_once(['x', 'X'])
        .map_or((value, value), |(width, height)| (width, height));
    let parse = |part: &str| {
        part.trim().parse::<u32>().map_err(|_| {
            ApiError::invalid(
                "invalid_size",
                format!("invalid size '{value}', expected N or NxN"),
            )
        })
    };
    let width = parse(width)?;
    let height = parse(height)?;
    if width != height {
        return Err(ApiError::invalid(
            "invalid_size",
            format!("only square sizes are supported, got {width}x{height}"),
        ));
    }
    validate_size(width)
}

fn query_values(raw: &str) -> (Option<String>, Option<String>, Option<String>) {
    let mut set = None;
    let mut background = None;
    let mut size = None;
    for (key, value) in url::form_urlencoded::parse(raw.as_bytes()) {
        match key.as_ref() {
            "set" => set = Some(value.into_owned()),
            "bg" | "bgset" | "background" => background = Some(value.into_owned()),
            "size" => size = Some(value.into_owned()),
            _ => {}
        }
    }
    (set, background, size)
}

fn parse_avatar_query(query: Option<&str>) -> Result<ParsedQuery, ApiError> {
    let (set, background, size) = query_values(query.unwrap_or_default());
    let size = size
        .as_deref()
        .map_or(Ok(PREVIEW_DEFAULT_SIZE), parse_size_text)?;
    Ok(ParsedQuery {
        set: parse_set(set.as_deref())?,
        background: parse_background(background.as_deref())?,
        size,
    })
}

fn invalid_seed_too_long() -> ApiError {
    ApiError::invalid(
        "invalid_seed",
        format!("seed must be at most {MAX_SEED_LEN} characters"),
    )
}

fn validate_seed(raw: &str) -> Result<String, ApiError> {
    let seed = raw.trim();
    if seed.is_empty() {
        return Err(ApiError::invalid("invalid_seed", "seed must not be blank"));
    }
    if seed.chars().count() > MAX_SEED_LEN {
        return Err(invalid_seed_too_long());
    }
    Ok(seed.to_owned())
}

fn validate_batch_seed(seed: Option<&str>) -> Result<String, ApiError> {
    match seed.map(str::trim).filter(|value| !value.is_empty()) {
        Some(seed) if seed.chars().count() > MAX_SEED_LEN => Err(invalid_seed_too_long()),
        Some(seed) => Ok(seed.to_owned()),
        None => Ok(random_base_seed()),
    }
}

fn encode_path_segment(seed: &str) -> String {
    let mut out = String::with_capacity(seed.len());
    for byte in seed.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

fn canonical_query(options: AvatarOptions) -> String {
    format!(
        "set={}&bg={}&size={}",
        options.set.as_str(),
        options.background.as_str(),
        options.size
    )
}

fn avatar_path(seed: &str, options: AvatarOptions) -> String {
    format!(
        "/api/v1/avatars/{}?{}",
        encode_path_segment(seed),
        canonical_query(options)
    )
}

fn metadata_path(seed: &str, options: AvatarOptions) -> String {
    format!(
        "/api/v1/avatars/{}/metadata?{}",
        encode_path_segment(seed),
        canonical_query(options)
    )
}

fn check_rate(
    state: &AppState,
    headers: &HeaderMap,
    peer: SocketAddr,
    units: u32,
) -> Result<(), ApiError> {
    let key = crate::proxy::client_ip(headers, peer, &state.config.trusted_proxies).to_string();
    if state.preview_rate.check_n(&key, units) {
        Ok(())
    } else {
        Err(ApiError::RateLimited)
    }
}

async fn render_api_avatar(
    state: &AppState,
    seed: &str,
    options: AvatarOptions,
) -> Result<CachedAvatar, ApiError> {
    let key = (
        seed.to_owned(),
        options.set.as_str().to_owned(),
        options.background.as_str().to_owned(),
        options.size,
    );
    if let Some(cached) = state.api_cache.get(&key) {
        return Ok(cached);
    }
    let url = avatar_url(&state.config.robohash_base, seed, &options).map_err(|failure| {
        error!("invalid ROBOHASH_BASE_URL: {failure}");
        ApiError::Misconfigured
    })?;
    let _permit = state
        .semaphore
        .acquire()
        .await
        .map_err(|_| ApiError::RendererBusy)?;
    let bytes = fetch_avatar(&state.client, &url).await.map_err(|failure| {
        warn!("api render {seed} failed: {failure}");
        ApiError::Unavailable
    })?;
    let sha256 = hex::encode(Sha256::digest(&bytes));
    let etag = format!("\"{sha256}\"");
    let cached = CachedAvatar {
        bytes,
        sha256,
        etag,
    };
    state.api_cache.put(key, cached.clone());
    Ok(cached)
}

fn header_value(value: &str) -> HeaderValue {
    HeaderValue::from_str(value).unwrap_or(HeaderValue::from_static(""))
}

fn avatar_headers(options: AvatarOptions, cached: &CachedAvatar) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("image/png"));
    headers.insert(CACHE_CONTROL, HeaderValue::from_static(API_CACHE_CONTROL));
    headers.insert(ETAG, header_value(&cached.etag));
    headers.insert("x-avatar-sha256", header_value(&cached.sha256));
    headers.insert(
        "x-avatar-set",
        HeaderValue::from_static(options.set.as_str()),
    );
    headers.insert(
        "x-avatar-background",
        HeaderValue::from_static(options.background.as_str()),
    );
    headers.insert("x-avatar-size", header_value(&options.size.to_string()));
    headers
}

fn matches_etag(headers: &HeaderMap, etag: &str) -> bool {
    let Some(value) = headers
        .get(IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
    else {
        return false;
    };
    value.split(',').map(str::trim).any(|candidate| {
        candidate == "*" || candidate == etag || candidate.strip_prefix("W/") == Some(etag)
    })
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct ApiEndpoint {
    method: &'static str,
    path: &'static str,
    description: &'static str,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct ApiIndex {
    name: &'static str,
    version: &'static str,
    description: &'static str,
    openapi: &'static str,
    endpoints: Vec<ApiEndpoint>,
}

/// `OpenAPI` 3.1 metadata and reusable schemas for this API.
#[derive(utoipa::OpenApi)]
#[openapi(
    info(
        title = "Avatar Generator API",
        version = "1.0.0",
        description = "RoboHash-compatible avatar rendering with deterministic seeds, metadata, ETags and batch generation. Public endpoints under /api/v1 are sessionless and rate limited per client IP."
    ),
    tags(
        (name = "api", description = "Discovery and contract"),
        (name = "avatars", description = "Avatar rendering and metadata")
    ),
    components(schemas(
        ApiIndex,
        ApiEndpoint,
        ErrorBody,
        Metadata,
        BatchRequest,
        SizeInput,
        BatchResponse,
        BatchAvatar
    ))
)]
struct ApiDoc;

/// Builds the versioned public router and its generated `OpenAPI` document.
pub fn router() -> (Router<AppState>, Arc<str>) {
    let (router, openapi) = OpenApiRouter::<AppState>::with_openapi(ApiDoc::openapi())
        .routes(routes!(index))
        .routes(routes!(openapi))
        .routes(routes!(avatar))
        .routes(routes!(metadata))
        .routes(routes!(batch))
        .split_for_parts();
    let json = openapi.to_pretty_json().unwrap_or_default();
    (router, Arc::from(json))
}

/// Discoverability document for the public API.
#[utoipa::path(
    get,
    path = "/api/v1",
    operation_id = "api_index",
    tag = "api",
    responses((status = 200, description = "API index", body = ApiIndex))
)]
pub(crate) async fn index() -> Json<ApiIndex> {
    Json(ApiIndex {
        name: "avatar-generator",
        version: "v1",
        description: "RoboHash-compatible avatar rendering with metadata, batch generation and ETags",
        openapi: "/api/v1/openapi.json",
        endpoints: vec![
            ApiEndpoint {
                method: "GET",
                path: "/api/v1/avatars/{seed}",
                description: "Render one deterministic PNG avatar",
            },
            ApiEndpoint {
                method: "GET",
                path: "/api/v1/avatars/{seed}/metadata",
                description: "Render one avatar and return its metadata",
            },
            ApiEndpoint {
                method: "POST",
                path: "/api/v1/batches",
                description: "Render a deterministic batch of derived avatars",
            },
        ],
    })
}

/// `OpenAPI` 3.1 document for the public API.
#[utoipa::path(
    get,
    path = "/api/v1/openapi.json",
    operation_id = "openapi_document",
    tag = "api",
    responses((
        status = 200,
        description = "OpenAPI 3.1 document",
        body = serde_json::Value,
        content_type = "application/json"
    ))
)]
pub async fn openapi(State(state): State<AppState>) -> Response {
    (
        [
            (CONTENT_TYPE, "application/json"),
            (CACHE_CONTROL, "public, max-age=300"),
        ],
        state.openapi.to_string(),
    )
        .into_response()
}

/// Renders one deterministic PNG avatar.
///
/// # Errors
///
/// Returns [`ApiError`] for invalid seed or query values, rate limits, or
/// renderer failures.
#[utoipa::path(
    get,
    path = "/api/v1/avatars/{seed}",
    operation_id = "render_avatar",
    tag = "avatars",
    params(
        ("seed" = String, Path, description = "Seed string, 1..=128 characters after trimming"),
        ("set" = Option<String>, Query, description = "RoboHash set: set1..set5 (default set1)"),
        ("bg" = Option<String>, Query, description = "Background: bg1, bg2 or none (default none)"),
        ("bgset" = Option<String>, Query, description = "Alias for bg"),
        ("background" = Option<String>, Query, description = "Alias for bg"),
        ("size" = Option<String>, Query, description = "Square size 16..=1024, accepts N or NxN with equal sides (default 300)")
    ),
    responses(
        (
            status = 200,
            description = "PNG avatar",
            body = String,
            content_type = "image/png",
            headers(
                ("ETag" = String, description = "Quoted SHA-256 of the PNG bytes"),
                ("Cache-Control" = String, description = "Public cache lifetime"),
                ("X-Avatar-Sha256" = String, description = "Lowercase hex SHA-256 of the PNG bytes"),
                ("X-Avatar-Set" = String, description = "Applied RoboHash set"),
                ("X-Avatar-Background" = String, description = "Applied background"),
                ("X-Avatar-Size" = String, description = "Applied square size in pixels")
            )
        ),
        (status = 304, description = "If-None-Match matched the current ETag"),
        (status = 400, description = "Invalid seed or query value", body = ErrorBody),
        (
            status = 429,
            description = "Rate limit exceeded",
            body = ErrorBody,
            headers(("Retry-After" = String, description = "Seconds until the budget resets"))
        ),
        (status = 500, description = "Renderer misconfigured", body = ErrorBody),
        (status = 502, description = "Renderer unavailable", body = ErrorBody),
        (status = 503, description = "Renderer busy", body = ErrorBody)
    )
)]
pub async fn avatar(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    AxumPath(raw_seed): AxumPath<String>,
    RawQuery(query): RawQuery,
) -> Result<Response, ApiError> {
    let seed = validate_seed(&raw_seed)?;
    let query = parse_avatar_query(query.as_deref())?;
    let options = AvatarOptions {
        set: query.set,
        background: query.background,
        size: query.size,
    };
    check_rate(&state, &headers, peer, 1)?;
    let cached = render_api_avatar(&state, &seed, options).await?;
    let response_headers = avatar_headers(options, &cached);
    if matches_etag(&headers, &cached.etag) {
        let mut response = Response::new(Body::empty());
        *response.status_mut() = StatusCode::NOT_MODIFIED;
        *response.headers_mut() = response_headers;
        return Ok(response);
    }
    let mut response = Response::new(Body::from(cached.bytes));
    *response.headers_mut() = response_headers;
    Ok(response)
}

#[derive(Debug, Serialize, ToSchema)]
struct Metadata {
    seed: String,
    set: &'static str,
    background: &'static str,
    size: u32,
    width: u32,
    height: u32,
    content_type: &'static str,
    bytes: usize,
    sha256: String,
    etag: String,
    url: String,
}

/// Renders one avatar and returns its metadata as JSON.
///
/// # Errors
///
/// Returns [`ApiError`] for invalid seed or query values, rate limits, or
/// renderer failures.
#[utoipa::path(
    get,
    path = "/api/v1/avatars/{seed}/metadata",
    operation_id = "avatar_metadata",
    tag = "avatars",
    params(
        ("seed" = String, Path, description = "Seed string, 1..=128 characters after trimming"),
        ("set" = Option<String>, Query, description = "RoboHash set: set1..set5 (default set1)"),
        ("bg" = Option<String>, Query, description = "Background: bg1, bg2 or none (default none)"),
        ("bgset" = Option<String>, Query, description = "Alias for bg"),
        ("background" = Option<String>, Query, description = "Alias for bg"),
        ("size" = Option<String>, Query, description = "Square size 16..=1024, accepts N or NxN with equal sides (default 300)")
    ),
    responses(
        (
            status = 200,
            description = "Avatar metadata",
            body = Metadata,
            headers(("Cache-Control" = String, description = "Public cache lifetime"))
        ),
        (status = 400, description = "Invalid seed or query value", body = ErrorBody),
        (
            status = 429,
            description = "Rate limit exceeded",
            body = ErrorBody,
            headers(("Retry-After" = String, description = "Seconds until the budget resets"))
        ),
        (status = 500, description = "Renderer misconfigured", body = ErrorBody),
        (status = 502, description = "Renderer unavailable", body = ErrorBody),
        (status = 503, description = "Renderer busy", body = ErrorBody)
    )
)]
pub async fn metadata(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    AxumPath(raw_seed): AxumPath<String>,
    RawQuery(query): RawQuery,
) -> Result<Response, ApiError> {
    let seed = validate_seed(&raw_seed)?;
    let query = parse_avatar_query(query.as_deref())?;
    let options = AvatarOptions {
        set: query.set,
        background: query.background,
        size: query.size,
    };
    check_rate(&state, &headers, peer, 1)?;
    let cached = render_api_avatar(&state, &seed, options).await?;
    let url = avatar_path(&seed, options);
    let payload = Metadata {
        seed,
        set: options.set.as_str(),
        background: options.background.as_str(),
        size: options.size,
        width: options.size,
        height: options.size,
        content_type: "image/png",
        bytes: cached.bytes.len(),
        sha256: cached.sha256,
        etag: cached.etag,
        url,
    };
    let mut response = Json(payload).into_response();
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static(API_CACHE_CONTROL));
    Ok(response)
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(untagged)]
enum SizeInput {
    Number(u32),
    Text(String),
}

#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct BatchRequest {
    #[serde(default)]
    seed: Option<String>,
    #[serde(default)]
    count: Option<u32>,
    #[serde(default)]
    set: Option<String>,
    #[serde(default, alias = "bg", alias = "bgset")]
    background: Option<String>,
    #[serde(default)]
    size: Option<SizeInput>,
}

#[derive(Debug, Serialize, ToSchema)]
struct BatchAvatar {
    index: u32,
    seed: String,
    url: String,
    metadata_url: String,
    sha256: String,
    etag: String,
    bytes: usize,
    width: u32,
    height: u32,
}

#[derive(Debug, Serialize, ToSchema)]
struct BatchResponse {
    base_seed: String,
    count: usize,
    set: &'static str,
    background: &'static str,
    size: u32,
    avatars: Vec<BatchAvatar>,
}

struct BatchPlan {
    base_seed: String,
    count: u32,
    options: AvatarOptions,
}

fn parse_batch_count(count: Option<u32>) -> Result<u32, ApiError> {
    let count = count.unwrap_or(1);
    if (MIN_COUNT..=MAX_COUNT).contains(&count) {
        Ok(count)
    } else {
        Err(ApiError::invalid(
            "invalid_count",
            format!("count must be between {MIN_COUNT} and {MAX_COUNT}"),
        ))
    }
}

fn parse_batch_options(request: &BatchRequest) -> Result<AvatarOptions, ApiError> {
    let set = parse_set(request.set.as_deref())?;
    let background = parse_background(request.background.as_deref())?;
    let size = match request.size.as_ref() {
        Some(SizeInput::Number(size)) => validate_size(*size)?,
        Some(SizeInput::Text(text)) => parse_size_text(text)?,
        None => PREVIEW_DEFAULT_SIZE,
    };
    Ok(AvatarOptions {
        set,
        background,
        size,
    })
}

fn parse_batch_request(
    payload: Result<Json<BatchRequest>, JsonRejection>,
) -> Result<BatchPlan, ApiError> {
    let Json(request) =
        payload.map_err(|rejection| ApiError::invalid("invalid_body", rejection.body_text()))?;
    let count = parse_batch_count(request.count)?;
    let options = parse_batch_options(&request)?;
    let base_seed = validate_batch_seed(request.seed.as_deref())?;
    Ok(BatchPlan {
        base_seed,
        count,
        options,
    })
}

fn batch_avatar(
    index: u32,
    seed: String,
    cached: CachedAvatar,
    options: AvatarOptions,
) -> BatchAvatar {
    let url = avatar_path(&seed, options);
    let metadata_url = metadata_path(&seed, options);
    BatchAvatar {
        index,
        seed,
        url,
        metadata_url,
        sha256: cached.sha256,
        etag: cached.etag,
        bytes: cached.bytes.len(),
        width: options.size,
        height: options.size,
    }
}

async fn render_batch(state: &AppState, plan: &BatchPlan) -> Result<Vec<BatchAvatar>, ApiError> {
    let seeds: Vec<(u32, String)> = (0..plan.count)
        .map(|index| (index, derive_seed(&plan.base_seed, index)))
        .collect();
    let rendered = futures_util::future::join_all(seeds.iter().map(|(index, seed)| async {
        render_api_avatar(state, seed, plan.options)
            .await
            .map(|cached| (*index, seed.clone(), cached))
    }))
    .await;
    let mut avatars = Vec::with_capacity(rendered.len());
    for item in rendered {
        let (index, seed, cached) = item?;
        avatars.push(batch_avatar(index, seed, cached, plan.options));
    }
    Ok(avatars)
}

/// Renders a deterministic batch of avatars derived from one base seed.
#[utoipa::path(
    post,
    path = "/api/v1/batches",
    operation_id = "render_batch",
    tag = "avatars",
    request_body = BatchRequest,
    responses(
        (status = 200, description = "Rendered batch", body = BatchResponse),
        (status = 400, description = "Invalid input", body = ErrorBody),
        (
            status = 429,
            description = "Rate limit exceeded",
            body = ErrorBody,
            headers(("Retry-After" = String, description = "Seconds until the budget resets"))
        ),
        (status = 500, description = "Renderer misconfigured", body = ErrorBody),
        (status = 502, description = "Renderer unavailable", body = ErrorBody),
        (status = 503, description = "Renderer busy", body = ErrorBody)
    )
)]
pub(crate) async fn batch(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    payload: Result<Json<BatchRequest>, JsonRejection>,
) -> Result<Response, ApiError> {
    let plan = parse_batch_request(payload)?;
    check_rate(&state, &headers, peer, plan.count)?;
    let avatars = render_batch(&state, &plan).await?;
    let count = avatars.len();
    Ok(Json(BatchResponse {
        base_seed: plan.base_seed,
        count,
        set: plan.options.set.as_str(),
        background: plan.options.background.as_str(),
        size: plan.options.size,
        avatars,
    })
    .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::response::IntoResponse;
    use std::sync::Arc;

    fn cached() -> CachedAvatar {
        CachedAvatar {
            bytes: vec![1, 2, 3],
            sha256: "abc".to_string(),
            etag: "\"abc\"".to_string(),
        }
    }

    #[test]
    fn cache_round_trip_expiry_and_bounds() {
        let cache = ApiCache::default();
        let key = (
            "seed".to_string(),
            "set1".to_string(),
            "none".to_string(),
            300,
        );
        assert!(cache.get(&key).is_none());
        cache.put(key.clone(), cached());
        assert_eq!(cache.get(&key).expect("cached").bytes, vec![1, 2, 3]);

        let expired = Instant::now()
            .checked_sub(API_CACHE_TTL + Duration::from_secs(1))
            .expect("instant supports subtraction");
        cache.entries.lock().unwrap().insert(
            (
                "old".to_string(),
                "set1".to_string(),
                "none".to_string(),
                300,
            ),
            CacheEntry {
                created: expired,
                avatar: cached(),
            },
        );
        assert!(
            cache
                .get(&(
                    "old".to_string(),
                    "set1".to_string(),
                    "none".to_string(),
                    300
                ))
                .is_none()
        );

        let capacity = u32::try_from(API_CACHE_CAPACITY).unwrap();
        for size in 16..=16 + capacity {
            cache.put(
                (
                    "seed".to_string(),
                    "set1".to_string(),
                    "none".to_string(),
                    size,
                ),
                cached(),
            );
        }
        let entries = cache.entries.lock().unwrap();
        assert!(entries.len() <= API_CACHE_CAPACITY);
        assert!(
            entries
                .get(&(
                    "seed".to_string(),
                    "set1".to_string(),
                    "none".to_string(),
                    16
                ))
                .is_none()
        );
        drop(entries);
    }

    #[test]
    fn cache_ignores_poisoned_lock() {
        let cache = Arc::new(ApiCache::new());
        let key = (
            "seed".to_string(),
            "set1".to_string(),
            "none".to_string(),
            300,
        );
        cache.put(key.clone(), cached());
        let poisoned = Arc::clone(&cache);
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = poisoned.entries.lock().unwrap();
            panic!("poison the api cache");
        }));
        assert!(cache.get(&key).is_none());
        cache.put(key, cached());
    }

    #[tokio::test]
    async fn api_errors_render_json_with_stable_codes() {
        let cases = [
            (
                ApiError::Invalid {
                    code: "invalid_size",
                    message: "bad".to_string(),
                },
                StatusCode::BAD_REQUEST,
                "invalid_size",
                false,
            ),
            (
                ApiError::RateLimited,
                StatusCode::TOO_MANY_REQUESTS,
                "rate_limited",
                true,
            ),
            (
                ApiError::RendererBusy,
                StatusCode::SERVICE_UNAVAILABLE,
                "renderer_busy",
                false,
            ),
            (
                ApiError::Misconfigured,
                StatusCode::INTERNAL_SERVER_ERROR,
                "renderer_misconfigured",
                false,
            ),
            (
                ApiError::Unavailable,
                StatusCode::BAD_GATEWAY,
                "renderer_unavailable",
                false,
            ),
        ];
        for (error, status, code, retry_after) in cases {
            let response = error.into_response();
            assert_eq!(response.status(), status);
            assert_eq!(
                response.headers().get(CONTENT_TYPE).unwrap(),
                "application/json"
            );
            if retry_after {
                assert_eq!(
                    response.headers().get(RETRY_AFTER).unwrap(),
                    RETRY_AFTER_SECONDS
                );
            } else {
                assert!(response.headers().get(RETRY_AFTER).is_none());
            }
            let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            let payload: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(payload["code"], code);
            assert!(
                payload["error"]
                    .as_str()
                    .is_some_and(|text| !text.is_empty())
            );
        }
    }

    #[test]
    fn parsers_default_to_expected_values() {
        let defaults = parse_avatar_query(None).expect("defaults");
        assert_eq!(defaults.set, RoboSet::Set1);
        assert_eq!(defaults.background, Background::None);
        assert_eq!(defaults.size, PREVIEW_DEFAULT_SIZE);

        let query =
            parse_avatar_query(Some("set=2&bgset=bg1&size=120x120&ignored=1")).expect("query");
        assert_eq!(query.set, RoboSet::Set2);
        assert_eq!(query.background, Background::Bg1);
        assert_eq!(query.size, 120);
    }

    #[test]
    fn parsers_accept_valid_values_and_bounds() {
        assert_eq!(parse_set(Some(" 5 ")).unwrap(), RoboSet::Set5);
        assert_eq!(parse_background(Some(" bg2 ")).unwrap(), Background::Bg2);
        assert_eq!(parse_background(Some("")).unwrap(), Background::None);
        for valid in ["300", " 120x120 ", "120X120", "16", "1024"] {
            assert!(parse_size_text(valid).is_ok(), "{valid}");
        }
        assert_eq!(validate_size(16).unwrap(), 16);
        assert_eq!(validate_seed("  hello  ").unwrap(), "hello");
        assert_eq!(validate_batch_seed(Some("  base  ")).unwrap(), "base");
        assert_ne!(validate_batch_seed(None).unwrap(), "");
        assert_ne!(validate_batch_seed(Some("   ")).unwrap(), "");
    }

    #[test]
    fn parsers_reject_invalid_values() {
        assert!(parse_set(Some("set9")).is_err());
        assert!(parse_background(Some("rainbow")).is_err());
        assert!(parse_avatar_query(Some("set=set9")).is_err());
        assert!(parse_avatar_query(Some("bg=rainbow")).is_err());
        assert!(parse_avatar_query(Some("size=abc")).is_err());
        for invalid in ["", "abc", "15", "2048", "100x200", "100x", "x100"] {
            assert!(parse_size_text(invalid).is_err(), "{invalid}");
        }
        assert!(validate_size(15).is_err());
        assert!(validate_seed("   ").is_err());
        assert!(validate_seed(&"x".repeat(MAX_SEED_LEN + 1)).is_err());
        assert!(validate_batch_seed(Some(&"x".repeat(MAX_SEED_LEN + 1))).is_err());
    }

    #[test]
    fn path_encoding_and_etag_matching_cover_edge_cases() {
        assert_eq!(
            encode_path_segment("a-b._~ /?#ü"),
            "a-b._~%20%2F%3F%23%C3%BC"
        );
        let options = AvatarOptions {
            set: RoboSet::Set2,
            background: Background::Bg1,
            size: 200,
        };
        assert_eq!(
            avatar_path("hello world", options),
            "/api/v1/avatars/hello%20world?set=set2&bg=bg1&size=200"
        );
        assert_eq!(
            metadata_path("hello world", options),
            "/api/v1/avatars/hello%20world/metadata?set=set2&bg=bg1&size=200"
        );
        let cached = cached();
        let headers = avatar_headers(options, &cached);
        assert_eq!(headers.get(ETAG).unwrap(), "\"abc\"");
        assert_eq!(headers.get("x-avatar-sha256").unwrap(), "abc");
        assert_eq!(headers.get("x-avatar-set").unwrap(), "set2");
        assert_eq!(headers.get("x-avatar-background").unwrap(), "bg1");
        assert_eq!(headers.get("x-avatar-size").unwrap(), "200");
        assert_eq!(header_value("\0").to_str().unwrap(), "");

        let mut incoming = HeaderMap::new();
        assert!(!matches_etag(&incoming, "\"abc\""));
        incoming.insert(IF_NONE_MATCH, HeaderValue::from_static("\"other\""));
        assert!(!matches_etag(&incoming, "\"abc\""));
        incoming.insert(IF_NONE_MATCH, HeaderValue::from_static("*"));
        assert!(matches_etag(&incoming, "\"abc\""));
        incoming.insert(
            IF_NONE_MATCH,
            HeaderValue::from_static("\"other\", \"abc\""),
        );
        assert!(matches_etag(&incoming, "\"abc\""));
        incoming.insert(IF_NONE_MATCH, HeaderValue::from_static("W/\"abc\""));
        assert!(matches_etag(&incoming, "\"abc\""));
    }
}
