use crate::AppState;
use crate::models::{
    AvatarOptions, AvatarRecord, AvatarView, Background, GenerateRequest, GenerateResponse,
    PREVIEW_DEFAULT_SIZE, PreviewQueryError, RoboSet, derive_seed, random_base_seed,
    validate_generate_request, validate_preview_size,
};
use crate::upstream::{UpstreamError, avatar_url, fetch_avatar};
use avatar_leptos::{IndexProps, Lang};
use axum::{
    Json,
    extract::{ConnectInfo, Path as AxumPath, Query, State},
    http::{
        HeaderMap, HeaderValue, StatusCode,
        header::{CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_TYPE, RETRY_AFTER, SET_COOKIE},
    },
    response::{Html, IntoResponse, Response},
};
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use std::io::{Cursor, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use tracing::{error, warn};
use uuid::Uuid;
use zip::CompressionMethod;
use zip::write::{SimpleFileOptions, ZipWriter};

const SESSION_COOKIE: &str = "avatar_session_id";
const LANG_COOKIE: &str = "lang";
const DEFAULT_LANG: &str = "pt-br";
const SESSION_COOKIE_MAX_AGE: i64 = crate::models::MAX_TTL_DAYS * 24 * 60 * 60;

fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    let cookie_header = headers.get("cookie")?.to_str().ok()?;
    cookie_header.split(';').find_map(|pair| {
        let (key, value) = pair.trim().split_once('=')?;
        let value = value.trim();
        (key.trim() == name && !value.is_empty()).then(|| value.to_string())
    })
}

fn session_id(headers: &HeaderMap) -> String {
    cookie_value(headers, SESSION_COOKIE).unwrap_or_else(|| Uuid::now_v7().to_string())
}

fn lang(headers: &HeaderMap) -> Lang {
    Lang::parse(&cookie_value(headers, LANG_COOKIE).unwrap_or_else(|| DEFAULT_LANG.to_string()))
}

fn session_cookie(session: &str) -> HeaderValue {
    HeaderValue::from_str(&format!(
        "{SESSION_COOKIE}={session}; Path=/; HttpOnly; Secure; SameSite=Lax; Max-Age={SESSION_COOKIE_MAX_AGE}"
    ))
    .expect("session cookie is ASCII")
}

/// Reads are scoped to the session that owns the record. A different owner
/// gets the same 404 as a missing record, so the answer never confirms that
/// the id exists.
fn safe_join(base: &Path, rel: &str) -> Option<PathBuf> {
    let candidate = base.join(rel);
    let canonical_base = base.canonicalize().ok()?;
    let canonical = candidate.canonicalize().ok()?;
    canonical.starts_with(&canonical_base).then_some(canonical)
}

pub async fn healthz() -> &'static str {
    "ok"
}

/// Leptos migration slice page: static document rendered by Leptos SSR.
pub async fn leptos_page() -> Html<String> {
    Html(avatar_leptos::page_html())
}

pub async fn index(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let session = session_id(&headers);
    let current_lang = lang(&headers);

    let records = match state.store.list_session(&session).await {
        Ok(records) => records,
        Err(error) => {
            error!("failed to list session {session}: {error}");
            return (StatusCode::INTERNAL_SERVER_ERROR, "internal error").into_response();
        }
    };
    let avatars: Vec<AvatarView> = records.iter().map(AvatarRecord::view).collect();

    let body = avatar_leptos::index_html(IndexProps {
        lang: current_lang.code().to_string(),
        texts: current_lang.texts(),
        default_ttl: state.config.default_ttl_days,
        max_ttl: crate::models::MAX_TTL_DAYS,
        max_session_avatars: crate::models::MAX_SESSION_AVATARS,
        avatars,
    });

    let mut response = Html(body).into_response();
    response
        .headers_mut()
        .insert(SET_COOKIE, session_cookie(&session));
    response
}

/// Why a generation request ended without avatars: the status and message the
/// JSON body carries.
pub struct GenerateFailure {
    pub status: StatusCode,
    pub message: String,
}

/// Releases the session capacity that a generation run did not consume.
struct ReservationGuard {
    session: String,
    remaining: usize,
    store: std::sync::Arc<crate::store::Store>,
}

impl Drop for ReservationGuard {
    fn drop(&mut self) {
        self.store
            .release_reservation(&self.session, self.remaining);
    }
}

type FetchedAvatar = (u32, String, Result<Vec<u8>, UpstreamError>);

/// Renders every avatar of a batch against the upstream, bounded by the
/// semaphore, and keeps the task order for the response.
async fn fetch_batch(
    state: &AppState,
    base_seed: &str,
    options: AvatarOptions,
    count: u32,
) -> Result<Vec<FetchedAvatar>, GenerateFailure> {
    let mut tasks = Vec::new();
    for index in 0..count {
        let seed = derive_seed(base_seed, index);
        let url = avatar_url(&state.config.robohash_base, &seed, &options).map_err(|e| {
            error!("invalid ROBOHASH_BASE_URL: {e}");
            GenerateFailure {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: "avatar renderer misconfigured".to_owned(),
            }
        })?;
        let client = state.client.clone();
        let semaphore = state.semaphore.clone();
        tasks.push(async move {
            let _permit = semaphore.acquire_owned().await;
            let result = fetch_avatar(&client, &url).await;
            (index, seed, result)
        });
    }
    Ok(futures_util::future::join_all(tasks).await)
}

async fn store_avatar_record(
    state: &AppState,
    session: &str,
    guard: &mut ReservationGuard,
    record: AvatarRecord,
    bytes: &[u8],
) -> Result<Option<AvatarView>, GenerateFailure> {
    let view = record.view();
    match state.store.save(record, bytes).await {
        Ok(()) => {
            guard.remaining = guard.remaining.saturating_sub(1);
            state.store.release_reservation(session, 1);
            Ok(Some(view))
        }
        Err(e) if e.kind() == std::io::ErrorKind::StorageFull => {
            warn!(session = %session, "storage quota refused the avatar");
            Err(GenerateFailure {
                status: StatusCode::INSUFFICIENT_STORAGE,
                message: e.to_string(),
            })
        }
        Err(e) => {
            error!("failed to persist avatar: {e}");
            Ok(None)
        }
    }
}

/// Saves the fetched avatars and reports the stored views in request order.
async fn store_batch(
    state: &AppState,
    session: &str,
    options: AvatarOptions,
    expires_at: DateTime<Utc>,
    guard: &mut ReservationGuard,
    fetched: Vec<FetchedAvatar>,
) -> Result<Vec<(u32, AvatarView)>, GenerateFailure> {
    let mut results = Vec::new();
    for (index, seed, result) in fetched {
        match result {
            Ok(bytes) => {
                let record = AvatarRecord {
                    id: Uuid::now_v7().to_string(),
                    seed,
                    options,
                    created_at: Utc::now(),
                    expires_at,
                    session_id: session.to_owned(),
                    bytes: 0,
                };
                if let Some(view) =
                    store_avatar_record(state, session, guard, record, &bytes).await?
                {
                    results.push((index, view));
                }
            }
            Err(e) => warn!("avatar {index} ({seed}) failed: {e}"),
        }
    }
    Ok(results)
}

fn generation_failure(status: StatusCode, message: impl Into<String>) -> GenerateFailure {
    GenerateFailure {
        status,
        message: message.into(),
    }
}

fn validate_generation(
    state: &AppState,
    payload: &GenerateRequest,
) -> Result<crate::models::ValidatedRequest, GenerateFailure> {
    validate_generate_request(payload, state.config.default_ttl_days)
        .map_err(|error| generation_failure(StatusCode::BAD_REQUEST, error.to_string()))
}

fn charge_generation(
    state: &AppState,
    peer: Option<SocketAddr>,
    headers: &HeaderMap,
    count: u32,
) -> Result<(), GenerateFailure> {
    // The budget buys avatars, not requests: asking for fifty costs fifty.
    let address = crate::proxy::client_ip_opt(headers, peer, &state.config.trusted_proxies);
    if state.rate.check_n(&address.to_string(), count) {
        Ok(())
    } else {
        Err(generation_failure(
            StatusCode::TOO_MANY_REQUESTS,
            "rate limit exceeded",
        ))
    }
}

async fn reserve_generation(
    state: &AppState,
    session: &str,
    count: u32,
) -> Result<ReservationGuard, GenerateFailure> {
    let count_usize = count as usize;
    if let Err(error) = state.store.can_admit(count_usize).await {
        warn!(session = %session, requested = count, "storage quota refused");
        return Err(generation_failure(
            StatusCode::INSUFFICIENT_STORAGE,
            error.to_string(),
        ));
    }
    if let Err(error) = state.store.reserve_capacity(session, count_usize).await {
        return Err(generation_failure(
            StatusCode::TOO_MANY_REQUESTS,
            error.to_string(),
        ));
    }
    Ok(ReservationGuard {
        session: session.to_owned(),
        remaining: count_usize,
        store: state.store.clone(),
    })
}

async fn render_generation(
    state: &AppState,
    session: &str,
    validated: &crate::models::ValidatedRequest,
    guard: &mut ReservationGuard,
) -> Result<Vec<AvatarView>, GenerateFailure> {
    let base_seed = validated.seed.clone().unwrap_or_else(random_base_seed);
    let options = validated.options;
    let expires_at = Utc::now() + ChronoDuration::days(validated.ttl_days);
    let fetched = fetch_batch(state, &base_seed, options, validated.count).await?;
    let mut results = store_batch(state, session, options, expires_at, guard, fetched).await?;
    results.sort_by_key(|(index, _)| *index);
    let avatars = results
        .into_iter()
        .map(|(_, view)| view)
        .collect::<Vec<_>>();
    if avatars.is_empty() {
        return Err(generation_failure(
            StatusCode::BAD_GATEWAY,
            "no avatars could be generated",
        ));
    }
    Ok(avatars)
}

/// One generation run: validation, quotas, the upstream fetch and the store.
///
/// `POST /generate` and the Leptos server function both call this, so the
/// rules and the error messages cannot diverge between the two surfaces.
///
/// # Errors
///
/// Returns [`GenerateFailure`] with the HTTP status and message when the
/// request is invalid (400), the rate or session budget is exhausted
/// (429 or 507), the renderer URL is misconfigured (500), or no avatar could
/// be generated (502).
pub async fn generate_avatars(
    state: &AppState,
    session: &str,
    peer: Option<SocketAddr>,
    headers: &HeaderMap,
    payload: &GenerateRequest,
) -> Result<Vec<AvatarView>, GenerateFailure> {
    let validated = validate_generation(state, payload)?;
    charge_generation(state, peer, headers, validated.count)?;
    let mut guard = reserve_generation(state, session, validated.count).await?;
    render_generation(state, session, &validated, &mut guard).await
}

pub async fn generate(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(payload): Json<GenerateRequest>,
) -> Response {
    let session = session_id(&headers);
    match generate_avatars(&state, &session, Some(peer), &headers, &payload).await {
        Ok(avatars) => {
            let mut response = Json(GenerateResponse {
                count: avatars.len(),
                avatars,
            })
            .into_response();
            response
                .headers_mut()
                .insert(SET_COOKIE, session_cookie(&session));
            response
        }
        Err(failure) => (
            failure.status,
            Json(serde_json::json!({ "error": failure.message })),
        )
            .into_response(),
    }
}

/// The application's generation core behind the slice's trait.
///
/// The server function only resolves this through the request context: the
/// store, the upstream client and the quotas stay here, in one implementation.
#[derive(Clone)]
pub struct AppAvatarGenerator {
    pub state: AppState,
}

impl avatar_leptos::AvatarGenerator for AppAvatarGenerator {
    fn generate(
        &self,
        request: avatar_leptos::GenerateRequest,
        parts: axum::http::request::Parts,
    ) -> avatar_leptos::generate::GenerateFuture {
        let state = self.state.clone();
        Box::pin(async move {
            let session = session_id(&parts.headers);
            let peer = parts
                .extensions
                .get::<ConnectInfo<SocketAddr>>()
                .map(|ConnectInfo(peer)| *peer);
            let payload = GenerateRequest {
                count: request.count,
                seed: request.seed,
                set: request.set,
                background: request.background,
                size: request.size,
                ttl_days: request.ttl_days,
            };
            generate_avatars(&state, &session, peer, &parts.headers, &payload)
                .await
                .map_err(|failure| avatar_leptos::GenerateFailure {
                    status: failure.status.as_u16(),
                    message: failure.message,
                })
        })
    }
}

const PREVIEW_SEED: &str = "avatar-preview";
const PREVIEW_CACHE: &str = "public, max-age=600";
const PREVIEW_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(3600);
const PREVIEW_CACHE_CAPACITY: usize = 96;

type PreviewKey = (String, u32);
type PreviewEntries = std::collections::HashMap<PreviewKey, (std::time::Instant, Vec<u8>)>;

/// Rendered previews only depend on (set, background, size), so a small
/// in-process cache turns a page of eight thumbnails into one render.
pub struct PreviewCache {
    entries: std::sync::Mutex<PreviewEntries>,
}

impl Default for PreviewCache {
    fn default() -> Self {
        Self::new()
    }
}

impl PreviewCache {
    #[must_use]
    pub fn new() -> Self {
        Self {
            entries: std::sync::Mutex::new(std::collections::HashMap::new()),
        }
    }

    fn get(&self, key: &(String, u32)) -> Option<Vec<u8>> {
        let entries = self.entries.lock().ok()?;
        let (created, bytes) = entries.get(key)?;
        let result = (created.elapsed() < PREVIEW_CACHE_TTL).then(|| bytes.clone());
        drop(entries);
        result
    }

    fn put(&self, key: (String, u32), bytes: Vec<u8>) {
        let Ok(mut entries) = self.entries.lock() else {
            return;
        };
        entries.retain(|_, (created, _)| created.elapsed() < PREVIEW_CACHE_TTL);
        if entries.len() >= PREVIEW_CACHE_CAPACITY {
            entries.clear();
        }
        entries.insert(key, (std::time::Instant::now(), bytes));
    }
}

#[derive(serde::Deserialize)]
pub struct PreviewQuery {
    set: String,
    background: Option<String>,
    size: Option<u32>,
}

fn bad_preview(message: &str) -> Response {
    (StatusCode::BAD_REQUEST, message.to_owned()).into_response()
}

fn preview_values(query: &PreviewQuery) -> Result<(RoboSet, Background, u32), String> {
    let set = RoboSet::parse(&query.set).map_err(|err| PreviewQueryError::from(err).to_string())?;
    let background = Background::parse(query.background.as_deref().unwrap_or("none"))
        .map_err(|err| PreviewQueryError::from(err).to_string())?;
    // Previews are not stored, so they take any square size the renderer
    // supports; only the bound matters.
    let size = validate_preview_size(query.size.unwrap_or(PREVIEW_DEFAULT_SIZE))
        .map_err(|err| err.to_string())?;
    Ok((set, background, size))
}

async fn preview_response(
    state: &AppState,
    set: RoboSet,
    background: Background,
    size: u32,
) -> Response {
    match render_preview(state, set, background, size).await {
        Ok(bytes) => png_preview(bytes),
        Err(PreviewError::Misconfigured) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            "avatar renderer misconfigured",
        )
            .into_response(),
        Err(_) => (StatusCode::BAD_GATEWAY, "preview unavailable").into_response(),
    }
}

/// Renders the UI previews through the same upstream as generation, so the
/// browser never depends on a third party and CSP can stay `self`.
pub async fn preview(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Query(query): Query<PreviewQuery>,
) -> Response {
    let (set, background, size) = match preview_values(&query) {
        Ok(values) => values,
        Err(message) => return bad_preview(&message),
    };

    let key = (format!("{}-{}", set.as_str(), background.as_str()), size);
    if let Some(bytes) = state.preview_cache.get(&key) {
        return png_preview(bytes);
    }

    // A page asks for nine previews at once, so previews get their own, larger
    // per-IP budget instead of starving generation.
    if !state
        .preview_rate
        .check(&crate::proxy::client_ip(&headers, peer, &state.config.trusted_proxies).to_string())
    {
        return (StatusCode::TOO_MANY_REQUESTS, "rate limit exceeded").into_response();
    }

    preview_response(&state, set, background, size).await
}

enum PreviewError {
    Misconfigured,
    Unavailable,
    Busy,
}

fn png_preview(bytes: Vec<u8>) -> Response {
    (
        [(CONTENT_TYPE, "image/png"), (CACHE_CONTROL, PREVIEW_CACHE)],
        bytes,
    )
        .into_response()
}

async fn render_preview(
    state: &AppState,
    set: RoboSet,
    background: Background,
    size: u32,
) -> Result<Vec<u8>, PreviewError> {
    let key = (format!("{}-{}", set.as_str(), background.as_str()), size);
    if let Some(bytes) = state.preview_cache.get(&key) {
        return Ok(bytes);
    }

    let url = avatar_url(
        &state.config.robohash_base,
        PREVIEW_SEED,
        &AvatarOptions {
            set,
            background,
            size,
        },
    )
    .map_err(|e| {
        error!("invalid ROBOHASH_BASE_URL: {e}");
        PreviewError::Misconfigured
    })?;

    let _permit = state
        .semaphore
        .acquire()
        .await
        .map_err(|_| PreviewError::Busy)?;
    let bytes = fetch_avatar(&state.client, &url).await.map_err(|e| {
        warn!("preview {url} failed: {e}");
        PreviewError::Unavailable
    })?;
    state.preview_cache.put(key, bytes.clone());
    Ok(bytes)
}

/// Fills the cache with the previews the first page asks for, so the first
/// visitor after a restart does not wait for nine renders. The renderer may
/// still be starting, so each key gets a few attempts.
pub async fn warm_previews(state: AppState) {
    for set in [
        RoboSet::Set1,
        RoboSet::Set2,
        RoboSet::Set3,
        RoboSet::Set4,
        RoboSet::Set5,
    ] {
        warm_key(&state, set, Background::Bg1, 120, 3).await;
    }
    for background in [Background::Bg2, Background::None] {
        warm_key(&state, RoboSet::Set1, background, 120, 3).await;
    }
    warm_key(&state, RoboSet::Set1, Background::Bg1, 300, 3).await;
    tracing::info!("preview cache warmed");
}

async fn warm_key(
    state: &AppState,
    set: RoboSet,
    background: Background,
    size: u32,
    attempts: u32,
) {
    for attempt in 0..attempts {
        if render_preview(state, set, background, size).await.is_ok() {
            return;
        }
        if attempt + 1 < attempts {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
    }
    warn!("preview warm-up skipped set={set:?} {size}px");
}

pub async fn get_avatar(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let session = session_id(&headers);
    match state.store.read_owned_image(&id, &session).await {
        Ok(Some(bytes)) => ([(CONTENT_TYPE, "image/png")], bytes).into_response(),
        Ok(None) => (StatusCode::NOT_FOUND, "avatar not found").into_response(),
        Err(e) => {
            error!("failed to read avatar {id}: {e}");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal error").into_response()
        }
    }
}

pub async fn download(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let session = session_id(&headers);
    match state.store.read_owned_image(&id, &session).await {
        Ok(Some(bytes)) => (
            [
                (CONTENT_TYPE, "image/png".to_string()),
                (
                    CONTENT_DISPOSITION,
                    format!("attachment; filename=\"{id}.png\""),
                ),
            ],
            bytes,
        )
            .into_response(),
        Ok(None) => (StatusCode::NOT_FOUND, "avatar not found").into_response(),
        Err(e) => {
            error!("failed to read avatar {id}: {e}");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal error").into_response()
        }
    }
}

pub async fn delete_avatar(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let session = session_id(&headers);
    match state.store.delete_owned(&id, &session).await {
        Ok(true) => Json(serde_json::json!({ "success": true })).into_response(),
        Ok(false) => (StatusCode::NOT_FOUND, "avatar not found").into_response(),
        Err(error) => {
            error!("failed to delete avatar {id}: {error}");
            (StatusCode::INTERNAL_SERVER_ERROR, "failed to delete avatar").into_response()
        }
    }
}

pub async fn clear_all(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let session = session_id(&headers);
    match state.store.clear_session(&session).await {
        Ok(count) => Json(serde_json::json!({ "success": true, "removed": count })).into_response(),
        Err(e) => {
            error!("failed to clear session {session}: {e}");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal error").into_response()
        }
    }
}

fn build_archive(entries: &[(String, Vec<u8>)]) -> std::io::Result<Vec<u8>> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    for (id, bytes) in entries {
        zip.start_file(format!("{id}.png"), options)
            .map_err(std::io::Error::other)?;
        zip.write_all(bytes)?;
    }
    zip.finish()
        .map(std::io::Cursor::into_inner)
        .map_err(std::io::Error::other)
}

fn archive_response(entries: &[(String, Vec<u8>)]) -> Response {
    match build_archive(entries) {
        Ok(data) => (
            [
                (CONTENT_TYPE, "application/zip".to_string()),
                (
                    CONTENT_DISPOSITION,
                    "attachment; filename=\"avatars.zip\"".to_string(),
                ),
            ],
            data,
        )
            .into_response(),
        Err(error) => {
            error!("failed to build archive: {error}");
            json_error(StatusCode::INTERNAL_SERVER_ERROR, "internal error")
        }
    }
}

fn json_error(status: StatusCode, message: &str) -> Response {
    (status, Json(serde_json::json!({ "error": message }))).into_response()
}

fn rate_limited_json(message: &str) -> Response {
    let mut response = json_error(StatusCode::TOO_MANY_REQUESTS, message);
    response
        .headers_mut()
        .insert(RETRY_AFTER, HeaderValue::from_static("60"));
    response
}

pub async fn download_all(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Response {
    let session = session_id(&headers);
    let records = match state.store.list_session(&session).await {
        Ok(records) => records,
        Err(error) => {
            error!("failed to list session {session}: {error}");
            return json_error(StatusCode::INTERNAL_SERVER_ERROR, "internal error");
        }
    };
    if records.is_empty() {
        return json_error(StatusCode::NOT_FOUND, "no avatars in this session");
    }

    let client = crate::proxy::client_ip(&headers, peer, &state.config.trusted_proxies);
    if !state.archive_rate.check(&client.to_string()) {
        return rate_limited_json("archive rate limit exceeded");
    }

    // One archive at a time: building one reads every PNG and holds the whole
    // ZIP in memory, so a second caller waits at the door instead of doubling
    // the peak.
    let Ok(_archive_slot) = state.archive_semaphore.clone().try_acquire_owned() else {
        return rate_limited_json("another archive is being built");
    };

    let total_size: u64 = records.iter().map(|record| record.bytes).sum();
    if total_size > u64::try_from(crate::models::MAX_ARCHIVE_BYTES).unwrap_or(u64::MAX) {
        return json_error(StatusCode::UNPROCESSABLE_ENTITY, "archive too large");
    }

    let entries = match state.store.read_session_images(&records).await {
        Ok(entries) => entries,
        Err(error) => {
            error!("failed to read session images: {error}");
            return json_error(StatusCode::INTERNAL_SERVER_ERROR, "internal error");
        }
    };
    archive_response(&entries)
}

pub async fn static_file(
    State(state): State<AppState>,
    AxumPath(path): AxumPath<String>,
) -> Response {
    let Some(file_path) = safe_join(&state.config.static_dir, &path) else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };

    if !file_path.is_file() {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }

    match tokio::fs::read(&file_path).await {
        Ok(data) => {
            let mime = mime_guess::from_path(&file_path).first_or_octet_stream();
            ([(CONTENT_TYPE, mime.as_ref())], data).into_response()
        }
        Err(e) => {
            let shown = file_path.to_string_lossy();
            error!("failed to read static file {shown}: {e}");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal error").into_response()
        }
    }
}

/// Serves the cargo-leptos bundle from `LEPTOS_SITE_ROOT/pkg`. A missing
/// bundle is a 404: the page keeps working through `app.js` alone.
pub async fn pkg_file(State(state): State<AppState>, AxumPath(path): AxumPath<String>) -> Response {
    let base = state.config.leptos_site_root.join("pkg");
    let Some(file_path) = safe_join(&base, &path) else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };

    if !file_path.is_file() {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }

    match tokio::fs::read(&file_path).await {
        Ok(data) => {
            let content_type = match file_path.extension().and_then(|ext| ext.to_str()) {
                Some("js") => "text/javascript",
                Some("wasm") => "application/wasm",
                Some("css") => "text/css",
                _ => "application/octet-stream",
            };
            ([(CONTENT_TYPE, content_type)], data).into_response()
        }
        Err(e) => {
            error!("failed to read bundle file {}: {e}", file_path.display());
            (StatusCode::INTERNAL_SERVER_ERROR, "internal error").into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{HeaderMap, HeaderValue};
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};

    #[test]
    fn cookie_value_returns_none_when_no_cookie_header() {
        let headers = HeaderMap::new();
        assert_eq!(cookie_value(&headers, "test"), None);
    }

    #[test]
    fn cookie_value_returns_none_when_cookie_not_found() {
        let mut headers = HeaderMap::new();
        headers.insert("cookie", HeaderValue::from_static("other=value"));
        assert_eq!(cookie_value(&headers, "test"), None);
    }

    #[test]
    fn cookie_value_returns_value_when_found() {
        let mut headers = HeaderMap::new();
        headers.insert(
            "cookie",
            HeaderValue::from_static("test=value123; other=value"),
        );
        assert_eq!(cookie_value(&headers, "test"), Some("value123".to_string()));
    }

    #[test]
    fn cookie_value_handles_multiple_cookies() {
        let mut headers = HeaderMap::new();
        headers.insert("cookie", HeaderValue::from_static("a=1; test=hello; b=2"));
        assert_eq!(cookie_value(&headers, "test"), Some("hello".to_string()));
    }

    #[test]
    fn cookie_value_returns_none_for_empty_value() {
        let mut headers = HeaderMap::new();
        headers.insert("cookie", HeaderValue::from_static("test=; other=value"));
        assert_eq!(cookie_value(&headers, "test"), None);
    }

    #[test]
    fn session_id_returns_cookie_when_present() {
        let mut headers = HeaderMap::new();
        headers.insert(
            "cookie",
            HeaderValue::from_static("avatar_session_id=test-session-123"),
        );
        assert_eq!(session_id(&headers), "test-session-123");
    }

    #[test]
    fn session_id_generates_uuid_when_missing() {
        let headers = HeaderMap::new();
        let id = session_id(&headers);
        assert!(uuid::Uuid::parse_str(&id).is_ok());
    }

    #[test]
    fn lang_parses_en() {
        let mut headers = HeaderMap::new();
        headers.insert("cookie", HeaderValue::from_static("lang=en"));
        assert_eq!(lang(&headers), Lang::En);
    }

    #[test]
    fn lang_parses_en_case_insensitive() {
        let mut headers = HeaderMap::new();
        headers.insert("cookie", HeaderValue::from_static("lang=EN"));
        assert_eq!(lang(&headers), Lang::En);
    }

    #[test]
    fn lang_defaults_to_pt_br_when_missing() {
        let headers = HeaderMap::new();
        assert_eq!(lang(&headers), Lang::PtBr);
    }

    #[test]
    fn lang_defaults_to_pt_br_when_invalid() {
        let mut headers = HeaderMap::new();
        headers.insert("cookie", HeaderValue::from_static("lang=fr"));
        assert_eq!(lang(&headers), Lang::PtBr);
    }

    #[test]
    fn spoofed_forwarded_for_never_reaches_the_bucket_key() {
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", HeaderValue::from_static("203.0.113.201"));
        let peer = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(1, 2, 3, 4)), 12345);
        let key = crate::proxy::client_ip(&headers, peer, &[]).to_string();
        assert_eq!(key, "1.2.3.4");
    }

    fn preview_key(size: u32) -> (String, u32) {
        ("set1-bg1".to_string(), size)
    }

    #[test]
    fn preview_cache_returns_what_it_stored() {
        let cache = PreviewCache::new();
        assert!(cache.get(&preview_key(120)).is_none());
        cache.put(preview_key(120), vec![1, 2, 3]);
        assert_eq!(cache.get(&preview_key(120)), Some(vec![1, 2, 3]));
        assert!(cache.get(&preview_key(300)).is_none());
    }

    #[test]
    fn preview_cache_stays_bounded() {
        let cache = PreviewCache::new();
        let capacity = u32::try_from(PREVIEW_CACHE_CAPACITY).unwrap();
        for size in 16..=16 + capacity {
            cache.put(preview_key(size), vec![0; 4]);
        }
        let len = cache.entries.lock().unwrap().len();
        assert!(len <= PREVIEW_CACHE_CAPACITY);
        assert_eq!(
            cache.get(&preview_key(16)),
            None,
            "oldest entries were evicted"
        );
    }
}

#[cfg(test)]
mod extra_tests {
    use super::*;
    use crate::config::Config;
    use crate::store::Store;
    use std::path::PathBuf;
    use std::sync::Arc;

    fn state(store: Arc<Store>, base: &str) -> AppState {
        let config = Config {
            port: 0,
            database_url: crate::config::DEFAULT_DATABASE_URL.to_string(),
            static_dir: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../static"),
            leptos_site_root: PathBuf::from("target/site"),
            robohash_base: base.to_string(),
            default_ttl_days: 1,
            cleanup_interval_secs: 600,
            max_upstream_concurrency: 2,
            rate_limit_per_minute: 30,
            preview_limit_per_minute: 240,
            max_total_avatars: crate::models::MAX_TOTAL_AVATARS,
            max_total_bytes: crate::models::MAX_TOTAL_BYTES,
            archive_limit_per_minute: 10,
            archive_concurrency: 1,
            trusted_proxies: Vec::new(),
        };
        crate::build_state(config, store)
    }

    #[test]
    fn preview_cache_default_and_poisoned_lookups_are_safe() {
        let cache = PreviewCache::default();
        let key = ("set1-bg1".to_string(), 120);
        cache.put(key.clone(), vec![1]);

        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = cache.entries.lock().unwrap();
            panic!("poison the preview cache");
        }));

        assert_eq!(cache.get(&key), None);
        cache.put(key, vec![2]);
    }

    #[tokio::test]
    async fn render_preview_returns_a_cached_render_without_the_network() {
        let db = crate::test_support::TestDb::new(crate::store::Limits::default()).await;
        let state = state(db.store.clone(), "http://127.0.0.1:9");
        state
            .preview_cache
            .put(("set1-none".to_string(), 80), vec![9, 9]);

        let bytes = render_preview(&state, RoboSet::Set1, Background::None, 80)
            .await
            .ok()
            .expect("cached render");
        assert_eq!(bytes, vec![9, 9]);
    }

    #[tokio::test]
    async fn warm_key_gives_up_after_its_attempts() {
        let db = crate::test_support::TestDb::new(crate::store::Limits::default()).await;
        let state = state(db.store.clone(), "not a url");
        warm_key(&state, RoboSet::Set1, Background::None, 80, 1).await;
        assert!(
            state
                .preview_cache
                .get(&("set1-none".to_string(), 80))
                .is_none()
        );
    }
}

#[cfg(test)]
mod failure_tests {
    use super::*;

    #[test]
    fn cookies_reject_invalid_utf8_and_pairs_without_a_value() {
        let mut headers = HeaderMap::new();
        headers.insert(
            "cookie",
            HeaderValue::from_bytes(b"lang=\xff").expect("opaque bytes"),
        );
        assert_eq!(cookie_value(&headers, "lang"), None);

        let mut headers = HeaderMap::new();
        headers.insert("cookie", HeaderValue::from_static("novalue; lang=en"));
        assert_eq!(cookie_value(&headers, "lang"), Some("en".to_string()));
    }

    #[test]
    fn archive_rejects_a_name_the_zip_format_cannot_store() {
        let entry = vec![("a".repeat(70_000), b"png".to_vec())];
        assert!(build_archive(&entry).is_err());
    }

    #[test]
    fn archive_response_maps_zip_errors_to_500() {
        let response = &[("a".repeat(70_000), b"png".to_vec())];
        assert_eq!(
            archive_response(response).status(),
            StatusCode::INTERNAL_SERVER_ERROR
        );
    }
}

#[cfg(test)]
mod warm_failure_tests {
    use super::*;
    use crate::config::Config;
    use std::path::PathBuf;

    #[tokio::test]
    async fn warm_key_retries_before_giving_up() {
        let db = crate::test_support::TestDb::new(crate::store::Limits::default()).await;
        let store = db.store.clone();
        let state = crate::build_state(
            Config {
                port: 0,
                database_url: crate::config::DEFAULT_DATABASE_URL.to_string(),
                static_dir: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../static"),
                leptos_site_root: PathBuf::from("target/site"),
                robohash_base: "not a url".to_string(),
                default_ttl_days: 1,
                cleanup_interval_secs: 600,
                max_upstream_concurrency: 2,
                rate_limit_per_minute: 30,
                preview_limit_per_minute: 240,
                max_total_avatars: crate::models::MAX_TOTAL_AVATARS,
                max_total_bytes: crate::models::MAX_TOTAL_BYTES,
                archive_limit_per_minute: 10,
                archive_concurrency: 1,
                trusted_proxies: Vec::new(),
            },
            store,
        );

        warm_key(&state, RoboSet::Set1, Background::None, 80, 2).await;
        assert!(
            state
                .preview_cache
                .get(&("set1-none".to_string(), 80))
                .is_none()
        );
    }
}
