use crate::models::{
    derive_seed, random_base_seed, validate_generate_request, validate_preview_size, AvatarOptions,
    AvatarRecord, AvatarView, Background, GenerateRequest, GenerateResponse, PreviewQueryError,
    RoboSet, PREVIEW_DEFAULT_SIZE,
};
use crate::upstream::{avatar_url, fetch_avatar};
use crate::AppState;
use askama::Template;
use axum::{
    extract::{ConnectInfo, Path as AxumPath, Query, State},
    http::{
        header::{CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_TYPE, SET_COOKIE},
        HeaderMap, HeaderValue, StatusCode,
    },
    response::{Html, IntoResponse, Response},
    Json,
};
use chrono::{Duration as ChronoDuration, Utc};
use std::io::{Cursor, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use tracing::{error, warn};
use uuid::Uuid;
use zip::write::{SimpleFileOptions, ZipWriter};
use zip::CompressionMethod;

const SESSION_COOKIE: &str = "avatar_session_id";
const LANG_COOKIE: &str = "lang";
const DEFAULT_LANG: &str = "pt-br";
const SESSION_COOKIE_MAX_AGE: i64 = crate::models::MAX_TTL_DAYS * 24 * 60 * 60;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Lang {
    PtBr,
    En,
}

impl Lang {
    fn parse(value: &str) -> Self {
        if value.eq_ignore_ascii_case("en") {
            Lang::En
        } else {
            Lang::PtBr
        }
    }
}

struct Texts {
    app_title: &'static str,
    page_title: &'static str,
    title: &'static str,
    lede: &'static str,
    count_label: &'static str,
    seed_label: &'static str,
    seed_placeholder: &'static str,
    seed_note: &'static str,
    set_label: &'static str,
    background_label: &'static str,
    preview_label: &'static str,
    preview_unavailable: &'static str,
    skip_to_content: &'static str,
    gallery_title: &'static str,
    empty_title: &'static str,
    empty_hint: &'static str,
    footer_note: &'static str,
    bg_none: &'static str,
    size_label: &'static str,
    ttl_label: &'static str,
    expires_label: &'static str,
    generate_btn: &'static str,
    download_all_btn: &'static str,
    clear_all_btn: &'static str,
    lang_nav_label: &'static str,
    count_hint: &'static str,
    new_tab: &'static str,
    avatar_alt: &'static str,
    download: &'static str,
    delete: &'static str,
    confirm_delete: &'static str,
    confirm_clear: &'static str,
    msg_generating: &'static str,
    msg_generated: &'static str,
    msg_deleted: &'static str,
    msg_cleared: &'static str,
    msg_error: &'static str,
    msg_invalid: &'static str,
    msg_ttl_invalid: &'static str,
}

fn texts(lang: Lang) -> Texts {
    match lang {
        Lang::En => Texts {
            app_title: "RoboHash Avatar Generator",
            page_title: "RoboHash Avatars",
            title: "RoboHash avatar generator",
            lede: "Seeded robot avatars from a local RoboHash library. Pick a set, a background and a size.",
            count_label: "How many",
            seed_label: "Seed",
            seed_placeholder: "Blank means random",
            seed_note: "A blank seed creates a random avatar.",
            set_label: "Set",
            background_label: "Background",
            preview_label: "Preview",
            preview_unavailable: "Preview unavailable",
            skip_to_content: "Skip to content",
            gallery_title: "Saved avatars",
            empty_title: "Nothing saved yet",
            empty_hint: "Generate a batch to see the files here.",
            footer_note: "Artwork from RoboHash, rendered on this server.",
            bg_none: "None",
            size_label: "Size",
            ttl_label: "Keep for (days)",
            expires_label: "expires",
            generate_btn: "Generate avatars",
            download_all_btn: "Download ZIP",
            clear_all_btn: "Clear all",
            lang_nav_label: "Language",
            count_hint: "1 to 50",
            new_tab: "(opens in a new tab)",
            avatar_alt: "Avatar",
            download: "Download",
            delete: "Delete",
            confirm_delete: "Delete this avatar?",
            confirm_clear: "Clear all avatars in this session? This cannot be undone.",
            msg_generating: "Generating avatars...",
            msg_generated: "Avatars generated.",
            msg_deleted: "Avatar deleted.",
            msg_cleared: "Session cleared.",
            msg_error: "Something went wrong. Please try again.",
            msg_invalid: "Enter a count between 1 and 50.",
            msg_ttl_invalid: "Enter days between 1 and 7.",
        },
        Lang::PtBr => Texts {
            app_title: "Gerador de Avatares RoboHash",
            page_title: "Avatares RoboHash",
            title: "Gerador de avatares RoboHash",
            lede: "Avatares de rob\u{f4} gerados por seed nesta m\u{e1}quina. Escolha conjunto, fundo e tamanho.",
            count_label: "Quantidade",
            seed_label: "Seed",
            seed_placeholder: "Vazio gera aleat\u{f3}ria",
            seed_note: "Seed vazia cria um avatar aleat\u{f3}rio.",
            set_label: "Conjunto",
            background_label: "Fundo",
            preview_label: "Pr\u{e9}via",
            preview_unavailable: "Pr\u{e9}via indispon\u{ed}vel",
            skip_to_content: "Pular para o conte\u{fa}do",
            gallery_title: "Avatares salvos",
            empty_title: "Nada salvo ainda",
            empty_hint: "Gere um lote para ver os arquivos aqui.",
            footer_note: "Arte do RoboHash, renderizada neste servidor.",
            bg_none: "Nenhum",
            size_label: "Tamanho",
            ttl_label: "Guardar por (dias)",
            expires_label: "expira em",
            generate_btn: "Gerar avatares",
            download_all_btn: "Baixar ZIP",
            clear_all_btn: "Limpar tudo",
            lang_nav_label: "Idioma",
            count_hint: "1 a 50",
            new_tab: "(abre em nova aba)",
            avatar_alt: "Avatar",
            download: "Baixar",
            delete: "Excluir",
            confirm_delete: "Excluir este avatar?",
            confirm_clear:
                "Limpar todos os avatares desta sess\u{e3}o? Isso n\u{e3}o pode ser desfeito.",
            msg_generating: "Gerando avatares...",
            msg_generated: "Avatares gerados.",
            msg_deleted: "Avatar exclu\u{ed}do.",
            msg_cleared: "Sess\u{e3}o limpa.",
            msg_error: "Algo deu errado. Tente novamente.",
            msg_invalid: "Informe uma quantidade entre 1 e 50.",
            msg_ttl_invalid: "Informe dias entre 1 e 7.",
        },
    }
}

#[derive(Template)]
#[template(path = "index.html")]
struct IndexTemplate {
    avatars: Vec<AvatarView>,
    lang: String,
    max_ttl: i64,
    default_ttl: i64,
    t: Texts,
}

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

fn client_key(headers: &HeaderMap, peer: SocketAddr, trust_forwarded: bool) -> String {
    if trust_forwarded {
        if let Some(forwarded) = headers
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split(',').next())
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
        {
            return forwarded;
        }
        if let Some(real) = headers
            .get("x-real-ip")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
        {
            return real;
        }
    }
    peer.ip().to_string()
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
fn owns(state: &AppState, headers: &HeaderMap, id: &str) -> bool {
    let session = session_id(headers);
    state
        .store
        .get(id)
        .is_some_and(|record| record.session_id == session)
}

fn safe_join(base: &Path, rel: &str) -> Option<PathBuf> {
    let candidate = base.join(rel);
    let canonical_base = base.canonicalize().ok()?;
    let canonical = candidate.canonicalize().ok()?;
    canonical.starts_with(&canonical_base).then_some(canonical)
}

pub async fn healthz() -> &'static str {
    "ok"
}

pub async fn index(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let session = session_id(&headers);
    let current_lang = lang(&headers);
    let lang_code = match current_lang {
        Lang::En => "en",
        Lang::PtBr => "pt-br",
    };

    let avatars: Vec<AvatarView> = state
        .store
        .list_session(&session)
        .iter()
        .map(AvatarRecord::view)
        .collect();

    let template = IndexTemplate {
        avatars,
        lang: lang_code.to_string(),
        default_ttl: state.config.default_ttl_days,
        max_ttl: crate::models::MAX_TTL_DAYS,
        t: texts(current_lang),
    };

    // askama compiles the template at build time and renders into a String,
    // so the only failure would be a write error that String cannot produce.
    let body = template.render().unwrap_or_default();

    let mut response = Html(body).into_response();
    response
        .headers_mut()
        .insert(SET_COOKIE, session_cookie(&session));
    response
}

pub async fn generate(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(payload): Json<GenerateRequest>,
) -> Response {
    let session = session_id(&headers);

    let validated = match validate_generate_request(&payload, state.config.default_ttl_days) {
        Ok(v) => v,
        Err(err) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "error": err.to_string() })),
            )
                .into_response();
        }
    };

    // The budget buys avatars, not requests: asking for fifty costs fifty.
    if !state.rate.check_n(
        &client_key(&headers, peer, state.config.trust_forwarded_headers),
        validated.count,
    ) {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(serde_json::json!({ "error": "rate limit exceeded" })),
        )
            .into_response();
    }

    if let Err(e) = state.store.can_admit(validated.count as usize) {
        warn!(session = %session, requested = validated.count, "storage quota refused");
        return (
            StatusCode::INSUFFICIENT_STORAGE,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response();
    }

    if let Err(e) = state
        .store
        .reserve_capacity(&session, validated.count as usize)
    {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response();
    }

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

    let mut guard = ReservationGuard {
        session: session.clone(),
        remaining: validated.count as usize,
        store: state.store.clone(),
    };

    let base_seed = validated.seed.clone().unwrap_or_else(random_base_seed);
    let options = validated.options;

    let expires_at = Utc::now() + ChronoDuration::days(validated.ttl_days);
    let mut results: Vec<(usize, AvatarView)> = Vec::new();

    let mut tasks = Vec::new();
    for index in 0..validated.count {
        let seed = derive_seed(&base_seed, index);
        let url = match avatar_url(&state.config.robohash_base, &seed, &options) {
            Ok(url) => url,
            Err(e) => {
                error!("invalid ROBOHASH_BASE_URL: {e}");
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({ "error": "avatar renderer misconfigured" })),
                )
                    .into_response();
            }
        };
        let client = state.client.clone();
        let semaphore = state.semaphore.clone();
        tasks.push(async move {
            let _permit = semaphore.acquire_owned().await;
            let result = fetch_avatar(&client, &url).await;
            (index, seed, result)
        });
    }

    for (index, seed, result) in futures_util::future::join_all(tasks).await {
        match result {
            Ok(bytes) => {
                let record = AvatarRecord {
                    id: Uuid::now_v7().to_string(),
                    seed,
                    options,
                    created_at: Utc::now(),
                    expires_at,
                    session_id: session.clone(),
                    bytes: 0,
                };
                let view = record.view();
                match state.store.save(record, &bytes) {
                    Ok(()) => {
                        guard.remaining = guard.remaining.saturating_sub(1);
                        state.store.release_reservation(&session, 1);
                        results.push((index as usize, view));
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::StorageFull => {
                        warn!(session = %session, "storage quota refused the avatar");
                        return (
                            StatusCode::INSUFFICIENT_STORAGE,
                            Json(serde_json::json!({ "error": e.to_string() })),
                        )
                            .into_response();
                    }
                    Err(e) => error!("failed to persist avatar: {e}"),
                }
            }
            Err(e) => warn!("avatar {index} ({seed}) failed: {e}"),
        }
    }

    results.sort_by_key(|(index, _)| *index);

    let avatars = results.into_iter().map(|(_, v)| v).collect::<Vec<_>>();

    let _guard = guard;

    if avatars.is_empty() {
        return (
            StatusCode::BAD_GATEWAY,
            Json(serde_json::json!({ "error": "no avatars could be generated" })),
        )
            .into_response();
    }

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
    pub fn new() -> Self {
        Self {
            entries: std::sync::Mutex::new(std::collections::HashMap::new()),
        }
    }

    fn get(&self, key: &(String, u32)) -> Option<Vec<u8>> {
        let entries = self.entries.lock().ok()?;
        let (created, bytes) = entries.get(key)?;
        (created.elapsed() < PREVIEW_CACHE_TTL).then(|| bytes.clone())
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

/// Renders the UI previews through the same upstream as generation, so the
/// browser never depends on a third party and CSP can stay `self`.
pub async fn preview(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Query(query): Query<PreviewQuery>,
) -> Response {
    let set = match RoboSet::parse(&query.set) {
        Ok(set) => set,
        Err(err) => {
            return (
                StatusCode::BAD_REQUEST,
                PreviewQueryError::from(err).to_string(),
            )
                .into_response();
        }
    };
    let background = match Background::parse(query.background.as_deref().unwrap_or("none")) {
        Ok(background) => background,
        Err(err) => {
            return (
                StatusCode::BAD_REQUEST,
                PreviewQueryError::from(err).to_string(),
            )
                .into_response();
        }
    };
    // Previews are not stored, so they take any square size the renderer
    // supports; only the bound matters.
    let size = match validate_preview_size(query.size.unwrap_or(PREVIEW_DEFAULT_SIZE)) {
        Ok(size) => size,
        Err(err) => return (StatusCode::BAD_REQUEST, err.to_string()).into_response(),
    };

    let key = (format!("{}-{}", set.as_str(), background.as_str()), size);
    if let Some(bytes) = state.preview_cache.get(&key) {
        return png_preview(bytes);
    }

    // A page asks for nine previews at once, so previews get their own, larger
    // per-IP budget instead of starving generation.
    if !state.preview_rate.check(&client_key(
        &headers,
        peer,
        state.config.trust_forwarded_headers,
    )) {
        return (StatusCode::TOO_MANY_REQUESTS, "rate limit exceeded").into_response();
    }

    match render_preview(&state, set, background, size).await {
        Ok(bytes) => png_preview(bytes),
        Err(PreviewError::Misconfigured) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            "avatar renderer misconfigured",
        )
            .into_response(),
        Err(_) => (StatusCode::BAD_GATEWAY, "preview unavailable").into_response(),
    }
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
    match state.store.read_owned_image(&id, &session) {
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
    match state.store.read_owned_image(&id, &session) {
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
    if !owns(&state, &headers, &id) {
        return (StatusCode::NOT_FOUND, "avatar not found").into_response();
    }

    if state.store.delete(&id) {
        Json(serde_json::json!({ "success": true })).into_response()
    } else {
        (StatusCode::INTERNAL_SERVER_ERROR, "failed to delete avatar").into_response()
    }
}

pub async fn clear_all(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let session = session_id(&headers);
    match state.store.clear_session(&session) {
        Ok(count) => Json(serde_json::json!({ "success": true, "removed": count })).into_response(),
        Err(e) => {
            error!("failed to clear session {session}: {e}");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal error").into_response()
        }
    }
}

fn build_archive(entries: &[(String, PathBuf)]) -> std::io::Result<Vec<u8>> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    for (id, path) in entries {
        let bytes = std::fs::read(path)?;
        zip.start_file(format!("{id}.png"), options)
            .map_err(std::io::Error::other)?;
        zip.write_all(&bytes)
            .expect("writing to an in-memory cursor cannot fail");
    }
    zip.finish()
        .map(|cursor| cursor.into_inner())
        .map_err(std::io::Error::other)
}

pub async fn download_all(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Response {
    let session = session_id(&headers);
    let records = state.store.list_session(&session);
    if records.is_empty() {
        return (StatusCode::NOT_FOUND, "no avatars in this session").into_response();
    }

    if !state.archive_rate.check(&client_key(
        &headers,
        peer,
        state.config.trust_forwarded_headers,
    )) {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(serde_json::json!({ "error": "archive rate limit exceeded" })),
        )
            .into_response();
    }

    // One archive at a time: building one reads every PNG and holds the whole
    // ZIP in memory, so a second caller waits at the door instead of doubling
    // the peak.
    let Ok(_archive_slot) = state.archive_semaphore.clone().try_acquire_owned() else {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(serde_json::json!({ "error": "another archive is being built" })),
        )
            .into_response();
    };

    let ids_and_paths: Vec<(String, PathBuf)> = records
        .iter()
        .map(|record| {
            let path = state
                .store
                .image_path(&record.id)
                .expect("stored records hold a valid id");
            (record.id.clone(), path)
        })
        .collect();
    let total_size: u64 = ids_and_paths
        .iter()
        .filter_map(|(_, path)| std::fs::metadata(path).ok())
        .map(|metadata| metadata.len())
        .sum();
    if total_size > crate::models::MAX_ARCHIVE_BYTES as u64 {
        return (
            StatusCode::PAYLOAD_TOO_LARGE,
            Json(serde_json::json!({ "error": "archive too large" })),
        )
            .into_response();
    }

    // Archives are capped at MAX_ARCHIVE_BYTES, so the copy is bounded and
    // small enough to build on this thread instead of bouncing to the pool.
    let data = match build_archive(&ids_and_paths) {
        Ok(data) => data,
        Err(e) => {
            error!("failed to build archive: {e}");
            return (StatusCode::INTERNAL_SERVER_ERROR, "internal error").into_response();
        }
    };

    (
        [
            (CONTENT_TYPE, "application/zip".to_string()),
            (
                CONTENT_DISPOSITION,
                "attachment; filename=\"avatars.zip\"".to_string(),
            ),
        ],
        data,
    )
        .into_response()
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
    fn client_key_uses_peer_when_trust_forwarded_false() {
        let headers = HeaderMap::new();
        let peer = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(1, 2, 3, 4)), 12345);
        let key = client_key(&headers, peer, false);
        assert_eq!(key, "1.2.3.4");
    }

    #[test]
    fn client_key_uses_x_forwarded_for_when_trust_forwarded_true() {
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-forwarded-for",
            HeaderValue::from_static("10.0.0.1, 10.0.0.2"),
        );
        let peer = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(1, 2, 3, 4)), 12345);
        let key = client_key(&headers, peer, true);
        assert_eq!(key, "10.0.0.1");
    }

    #[test]
    fn client_key_uses_x_real_ip_when_x_forwarded_for_missing() {
        let mut headers = HeaderMap::new();
        headers.insert("x-real-ip", HeaderValue::from_static("192.168.1.1"));
        let peer = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(1, 2, 3, 4)), 12345);
        let key = client_key(&headers, peer, true);
        assert_eq!(key, "192.168.1.1");
    }

    #[test]
    fn client_key_falls_back_to_peer_when_headers_invalid() {
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", HeaderValue::from_static(""));
        let peer = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(5, 6, 7, 8)), 12345);
        let key = client_key(&headers, peer, true);
        assert_eq!(key, "5.6.7.8");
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
        for size in 16..16 + PREVIEW_CACHE_CAPACITY as u32 + 1 {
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

    fn state(dir: &std::path::Path, base: &str) -> AppState {
        let store = Arc::new(Store::new(dir.to_path_buf()).unwrap());
        let config = Config {
            port: 0,
            data_dir: dir.to_path_buf(),
            static_dir: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("static"),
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
            trust_forwarded_headers: false,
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
        let dir = tempfile::TempDir::new().unwrap();
        let state = state(dir.path(), "http://127.0.0.1:9");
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
        let dir = tempfile::TempDir::new().unwrap();
        let state = state(dir.path(), "not a url");
        warm_key(&state, RoboSet::Set1, Background::None, 80, 1).await;
        assert!(state
            .preview_cache
            .get(&("set1-none".to_string(), 80))
            .is_none());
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
    fn archive_rejects_a_path_that_is_not_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let entry = vec![(
            "00000000-0000-0000-0000-000000000000".to_string(),
            dir.path().to_path_buf(),
        )];
        assert!(build_archive(&entry).is_err());
    }

    #[test]
    fn archive_rejects_a_name_the_zip_format_cannot_store() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("x.png");
        std::fs::write(&file, b"png").unwrap();
        let entry = vec![("a".repeat(70_000), file)];
        assert!(build_archive(&entry).is_err());
    }
}

#[cfg(test)]
mod warm_failure_tests {
    use super::*;
    use crate::config::Config;
    use crate::store::Store;
    use std::path::PathBuf;
    use std::sync::Arc;

    #[tokio::test]
    async fn warm_key_retries_before_giving_up() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::new(dir.path().to_path_buf()).unwrap());
        let state = crate::build_state(
            Config {
                port: 0,
                data_dir: dir.path().to_path_buf(),
                static_dir: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("static"),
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
                trust_forwarded_headers: false,
            },
            store,
        );

        warm_key(&state, RoboSet::Set1, Background::None, 80, 2).await;
        assert!(state
            .preview_cache
            .get(&("set1-none".to_string(), 80))
            .is_none());
    }
}
