//! Workers bindings and HTTP handlers.
//!
//! Storage is R2 only: the PNG at `avatars/<session>/<id>.png` and its session
//! record in the object metadata, so a generate writes that object and nothing
//! else. The generation path runs in waves of at most six upstream requests and
//! refuses a batch whose fetch + put cost does not fit `MAX_SUBREQUESTS`, before
//! the first request leaves.

// The Worker runtime is single-threaded and its Request/Response/R2 handles
// are Rc-backed, so handler futures are never required to be Send.
#![allow(clippy::future_not_send)]

use crate::budget::{parse_concurrency, parse_limit, SubrequestBudget};
use crate::contract::{
    archive_admission, avatar_key, avatar_url, cookie_value, derive_seed, is_png, random_base_seed,
    session_cookie, session_prefix, valid_session, validate_generate_request,
    validate_preview_size, AppError, AvatarOptions, AvatarRecord, AvatarView, Background,
    GenerateRequest, GenerateResponse, PreviewQueryError, RoboSet, SessionIndex, DEFAULT_TTL_DAYS,
    MAX_ARCHIVE_BYTES, MAX_AVATAR_BYTES, MAX_TTL_DAYS, META_EXPIRES_AT, PREVIEW_DEFAULT_SIZE,
    PREVIEW_SEED,
};
use crate::html::{render_page, PageModel};
use crate::texts::Lang;
use crate::waves::waves;
use crate::zipstream::{zip_stream, BlobSource, ChunkStream, ZipEntry, ZipError};
use chrono::Utc;
use futures_util::future::{join_all, select, Either};
use futures_util::{StreamExt, TryStreamExt as _};
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;
use worker::{
    console_error, console_warn, event, Bucket, Context, Delay, Env, Error, Fetch, Headers, Method,
    Object, Request, Response, Result, RouteContext, Router, ScheduleContext, ScheduledEvent,
};

const SESSION_COOKIE: &str = "avatar_session_id";
const LANG_COOKIE: &str = "lang";
const PREVIEW_CACHE_CONTROL: &str = "public, max-age=600";
const CONCURRENCY_LIMIT: usize = crate::contract::MAX_UPSTREAM_CONCURRENCY;
const UPSTREAM_TIMEOUT_SECS: u64 = 10;

const STYLE_CSS: &[u8] = include_bytes!("../../../static/style.css");
const APP_JS: &[u8] = include_bytes!("../../../static/app.js");
const HYDRATE_JS: &[u8] = include_bytes!("../../../static/hydrate.js");
const FAVICON_ICO: &[u8] = include_bytes!("../../../static/favicon.ico");
const FAVICON_SVG: &[u8] = include_bytes!("../../../static/favicon.svg");
const FAVICON_32: &[u8] = include_bytes!("../../../static/favicon-32.png");
const FAVICON_180: &[u8] = include_bytes!("../../../static/favicon-180.png");

/// Handles one fetch invocation, adding the security headers to the response.
///
/// # Errors
///
/// Returns a Worker error when the response cannot be built or a route fails.
#[event(fetch)]
pub async fn fetch(req: Request, env: Env, _ctx: Context) -> Result<Response> {
    let mut response = match router().run(req, env).await {
        Ok(response) => response,
        Err(_) => Response::error("internal error", 500)?,
    };
    secure(&mut response);
    Ok(response)
}

#[event(scheduled)]
pub async fn scheduled(_event: ScheduledEvent, env: Env, _ctx: ScheduleContext) {
    let site = Site::from_env(&env);
    if let Err(error) = purge_expired(&site).await {
        console_error!("cleanup failed: {error}");
    }
}

fn router() -> Router<'static, ()> {
    Router::new()
        .get_async("/healthz", healthz)
        .get_async("/", index)
        .post_async("/generate", generate)
        .get_async("/preview", preview)
        .get_async("/avatar/:id", get_avatar)
        .delete_async("/avatar/:id", delete_avatar)
        .get_async("/download/:id", download)
        .get_async("/download-all", download_all)
        .post_async("/clear-all", clear_all)
        .get_async("/static/*path", static_file)
        .get_async("/favicon.ico", favicon)
}

struct Site {
    env: Env,
}

impl Site {
    fn from_env(env: &Env) -> Self {
        Self { env: env.clone() }
    }

    fn var(&self, name: &str) -> Option<String> {
        self.env.var(name).ok().map(|value| value.to_string())
    }

    fn ttl_days(&self) -> i64 {
        self.var("TTL_DAYS")
            .and_then(|value| value.trim().parse::<i64>().ok())
            .map_or(DEFAULT_TTL_DAYS, |days| days.clamp(1, MAX_TTL_DAYS))
    }

    fn default_ttl(&self) -> i64 {
        self.ttl_days()
    }

    fn max_subrequests(&self) -> u32 {
        parse_limit(self.var("MAX_SUBREQUESTS").as_deref())
    }

    fn concurrency(&self) -> usize {
        parse_concurrency(self.var("MAX_UPSTREAM_CONCURRENCY").as_deref()).min(CONCURRENCY_LIMIT)
    }

    fn robohash_base(&self) -> String {
        self.var("ROBOHASH_BASE_URL")
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| "https://robohash.org".to_string())
    }

    fn bucket(&self) -> std::result::Result<Bucket, AppError> {
        self.env.bucket("AVATARS").map_err(|_| AppError::Storage)
    }

    /// The session view comes from R2: one listing under the session prefix,
    /// each record read back from its object metadata. Nothing is written on
    /// this path, so a burst of generates costs no extra storage write and has
    /// no daily quota to exhaust.
    async fn session_index(&self, session: &str) -> std::result::Result<SessionIndex, AppError> {
        let bucket = self.bucket()?;
        let prefix = session_prefix(session);
        let mut records = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let mut list = bucket
                .list()
                .prefix(prefix.clone())
                .include(vec![worker::Include::CustomMetadata]);
            if let Some(cursor) = &cursor {
                list = list.cursor(cursor.clone());
            }
            let listed = list.execute().await.map_err(|error| {
                console_error!("session listing failed for {prefix}: {error}");
                AppError::StorageUnavailable
            })?;
            for object in listed.objects() {
                if let Ok(metadata) = object.custom_metadata() {
                    if let Some(record) = AvatarRecord::from_metadata(&metadata) {
                        records.push(record);
                    }
                }
            }
            if !listed.truncated() {
                break;
            }
            cursor = listed.cursor();
            if cursor.is_none() {
                break;
            }
        }
        Ok(SessionIndex::from_records(records, Utc::now()))
    }

    async fn fetch_png(
        &self,
        seed: &str,
        options: &AvatarOptions,
    ) -> std::result::Result<Vec<u8>, AppError> {
        let url = avatar_url(&self.robohash_base(), seed, options)
            .map_err(|_| AppError::Misconfigured)?;
        self.fetch_png_url(&url).await
    }

    async fn fetch_png_url(&self, url: &str) -> std::result::Result<Vec<u8>, AppError> {
        let request = Request::new(url, Method::Get).map_err(|_| AppError::UpstreamFailed)?;
        // The Axum deployment gives the upstream ten seconds; a Worker
        // invocation has no default fetch timeout, so race it here.
        let fetch = Fetch::Request(request);
        let send = Box::pin(fetch.send());
        let timeout = Box::pin(Delay::from(Duration::from_secs(UPSTREAM_TIMEOUT_SECS)));
        let mut response = match select(send, timeout).await {
            Either::Left((result, _)) => result.map_err(|_| AppError::UpstreamFailed)?,
            Either::Right(_) => return Err(AppError::UpstreamFailed),
        };
        if response.status_code() != 200 {
            return Err(AppError::UpstreamFailed);
        }
        let content_type = response
            .headers()
            .get("content-type")
            .ok()
            .flatten()
            .unwrap_or_default();
        if !content_type.starts_with("image/png") {
            return Err(AppError::UpstreamFailed);
        }
        let bytes = response
            .bytes()
            .await
            .map_err(|_| AppError::UpstreamFailed)?;
        if bytes.len() > MAX_AVATAR_BYTES || !is_png(&bytes) {
            return Err(AppError::UpstreamFailed);
        }
        Ok(bytes)
    }

    async fn allow(&self, binding: &str, key: &str) -> std::result::Result<bool, AppError> {
        let limiter = self
            .env
            .rate_limiter(binding)
            .map_err(|_| AppError::Storage)?;
        let outcome = limiter
            .limit(key.to_string())
            .await
            .map_err(|_| AppError::Storage)?;
        Ok(outcome.success)
    }

    async fn put_object(
        &self,
        key: &str,
        bytes: Vec<u8>,
        metadata: std::collections::HashMap<String, String>,
    ) -> std::result::Result<(), AppError> {
        let bucket = self.bucket()?;
        bucket
            .put(key, bytes)
            .custom_metadata(metadata)
            .execute()
            .await
            .map_err(|_| AppError::Storage)?;
        Ok(())
    }

    async fn get_object(&self, key: &str) -> std::result::Result<Option<Vec<u8>>, AppError> {
        let bucket = self.bucket()?;
        let object = bucket
            .get(key)
            .execute()
            .await
            .map_err(|_| AppError::Storage)?;
        let Some(object) = object else {
            return Ok(None);
        };
        let Some(body) = object.body() else {
            return Ok(None);
        };
        body.bytes().await.map(Some).map_err(|_| AppError::Storage)
    }

    async fn delete_object(&self, key: &str) -> std::result::Result<(), AppError> {
        let bucket = self.bucket()?;
        bucket.delete(key).await.map_err(|_| AppError::Storage)
    }

    /// The PNG for one (session, id), or `None` when it is absent or expired.
    /// Ownership is the key prefix plus the session cookie the handler read, so
    /// one object read answers the whole request.
    async fn owned_png(
        &self,
        session: &str,
        id: &str,
    ) -> std::result::Result<Option<Vec<u8>>, AppError> {
        let bucket = self.bucket()?;
        let object = bucket
            .get(avatar_key(session, id))
            .execute()
            .await
            .map_err(|_| AppError::Storage)?;
        let Some(object) = object else {
            return Ok(None);
        };
        if expired(&object) {
            return Ok(None);
        }
        let Some(body) = object.body() else {
            return Ok(None);
        };
        body.bytes().await.map(Some).map_err(|_| AppError::Storage)
    }

    /// True only for an object that exists and has not passed its expiry.
    async fn object_is_live(&self, key: &str) -> std::result::Result<bool, AppError> {
        let bucket = self.bucket()?;
        let object = bucket.head(key).await.map_err(|_| AppError::Storage)?;
        Ok(object.is_some_and(|object| !expired(&object)))
    }
}

struct R2Source {
    bucket: Bucket,
}

impl BlobSource for R2Source {
    fn open(&self, key: &str) -> ChunkStream<'_> {
        let bucket = self.bucket.clone();
        let key = key.to_string();
        Box::pin(async_stream::try_stream! {
            let object = bucket
                .get(key)
                .execute()
                .await
                .map_err(|error| ZipError::Source(error.to_string()))?
                .ok_or_else(|| ZipError::Source("avatar object is missing".to_string()))?;
            let body = object
                .body()
                .ok_or_else(|| ZipError::Source("avatar object has no body".to_string()))?;
            let mut stream = body
                .stream()
                .map_err(|error| ZipError::Source(error.to_string()))?;
            while let Some(chunk) = stream.next().await {
                let chunk = chunk.map_err(|error| ZipError::Source(error.to_string()))?;
                yield chunk;
            }
        })
    }
}

async fn healthz(_req: Request, _ctx: RouteContext<()>) -> Result<Response> {
    Response::ok("ok")
}

async fn index(req: Request, ctx: RouteContext<()>) -> Result<Response> {
    let site = Site::from_env(&ctx.env);
    let session = session_id(&req);
    let lang = language(&req);
    match site.session_index(&session).await {
        Ok(index) => {
            let live = index.live(Utc::now());
            let model = PageModel::for_records(lang.code(), site.default_ttl(), &live);
            let mut response = Response::from_html(render_page(&model))?;
            response
                .headers_mut()
                .set("Set-Cookie", &session_cookie(&session))?;
            Ok(response)
        }
        Err(error) => failure(&error),
    }
}

async fn generate(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    let site = Site::from_env(&ctx.env);
    let headers = req.headers().clone();
    let session = session_id(&req);
    let ip = client_ip(&headers);
    let Ok(payload) = req.json::<GenerateRequest>().await else {
        return failure(&AppError::InvalidBody);
    };

    let validated = match validate_generate_request(&payload, site.default_ttl()) {
        Ok(validated) => validated,
        Err(error) => return failure(&AppError::Validation(error.to_string())),
    };

    match site.allow("RATE_LIMITER", &ip).await {
        Ok(true) => {}
        Ok(false) => return failure(&AppError::RateLimited),
        Err(error) => return failure(&error),
    }

    let mut budget = SubrequestBudget::new(site.max_subrequests());
    if let Err(error) = budget.admit_batch(validated.count) {
        return failure(&error);
    }

    let index = match site.session_index(&session).await {
        Ok(index) => index,
        Err(error) => return failure(&error),
    };
    if let Err(error) = index.admit(validated.count) {
        return failure(&error);
    }

    let base_seed = validated.seed.clone().unwrap_or_else(random_base_seed);
    let options = validated.options;
    let mut generated: Vec<(u32, AvatarRecord)> = Vec::new();
    let mut storage_failed = false;

    for wave in waves(validated.count, site.concurrency()) {
        let mut futures = Vec::with_capacity(wave.len());
        for position in &wave {
            let seed = derive_seed(&base_seed, *position);
            let site_ref = &site;
            futures.push(async move {
                let result = site_ref.fetch_png(&seed, &options).await;
                (*position, seed, result)
            });
        }

        for (position, seed, result) in join_all(futures).await {
            let bytes = match result {
                Ok(bytes) => bytes,
                Err(error) => {
                    console_warn!("avatar {position} failed: {error}");
                    continue;
                }
            };
            let mut record = AvatarRecord::new(
                seed,
                options,
                session.clone(),
                validated.ttl_days,
                bytes.len() as u64,
            );
            record.bytes = bytes.len() as u64;
            let key = avatar_key(&session, &record.id);
            let Some(metadata) = record.metadata() else {
                storage_failed = true;
                console_error!("avatar {position} record could not be serialised");
                continue;
            };
            match site.put_object(&key, bytes, metadata).await {
                Ok(()) => generated.push((position, record)),
                Err(error) => {
                    storage_failed = true;
                    console_warn!("avatar {position} could not be stored: {error}");
                }
            }
        }
    }

    if generated.is_empty() {
        if storage_failed {
            console_error!("no avatar could be stored for session {session}");
            return failure(&AppError::StorageUnavailable);
        }
        return failure(&AppError::UpstreamFailed);
    }

    generated.sort_by_key(|(position, _)| *position);
    let avatars: Vec<AvatarView> = generated.iter().map(|(_, record)| record.view()).collect();

    let mut response = Response::from_json(&GenerateResponse {
        count: avatars.len(),
        avatars,
    })?;
    response
        .headers_mut()
        .set("Set-Cookie", &session_cookie(&session))?;
    Ok(response)
}

#[derive(Deserialize)]
struct PreviewQuery {
    set: String,
    background: Option<String>,
    size: Option<u32>,
}

async fn preview(req: Request, ctx: RouteContext<()>) -> Result<Response> {
    let site = Site::from_env(&ctx.env);
    let Ok(query) = req.query::<PreviewQuery>() else {
        return failure(&AppError::Validation("invalid preview query".into()));
    };
    let set = match RoboSet::parse(&query.set) {
        Ok(set) => set,
        Err(error) => {
            return failure(&AppError::Validation(
                PreviewQueryError::from(error).to_string(),
            ))
        }
    };
    let background = match Background::parse(query.background.as_deref().unwrap_or("none")) {
        Ok(background) => background,
        Err(error) => {
            return failure(&AppError::Validation(
                PreviewQueryError::from(error).to_string(),
            ))
        }
    };
    let preview_size = match validate_preview_size(query.size.unwrap_or(PREVIEW_DEFAULT_SIZE)) {
        Ok(validated_size) => validated_size,
        Err(error) => return failure(&AppError::Validation(error.to_string())),
    };

    let ip = client_ip(req.headers());
    match site.allow("PREVIEW_RATE_LIMITER", &ip).await {
        Ok(true) => {}
        Ok(false) => return failure(&AppError::RateLimited),
        Err(error) => return failure(&error),
    }

    let key = preview_key(set, background, preview_size);
    let mut budget = SubrequestBudget::new(site.max_subrequests());
    if let Err(error) = budget.charge(1) {
        return failure(&error);
    }
    match site.get_object(&key).await {
        Ok(Some(bytes)) => return png(bytes, Some(PREVIEW_CACHE_CONTROL)),
        Ok(None) => {}
        Err(error) => return failure(&error),
    }

    if let Err(error) = budget.charge(2) {
        return failure(&error);
    }
    let options = AvatarOptions {
        set,
        background,
        size: preview_size,
    };
    let bytes = match site.fetch_png(PREVIEW_SEED, &options).await {
        Ok(bytes) => bytes,
        Err(error) => return failure(&error),
    };
    if let Err(error) = site
        .put_object(&key, bytes.clone(), std::collections::HashMap::new())
        .await
    {
        // A cache write failure must not hide a render that succeeded.
        console_warn!("preview cache write failed: {error}");
    }
    png(bytes, Some(PREVIEW_CACHE_CONTROL))
}

fn png(bytes: Vec<u8>, cache_control: Option<&str>) -> Result<Response> {
    let mut response = Response::from_bytes(bytes)?;
    response.headers_mut().set("Content-Type", "image/png")?;
    if let Some(value) = cache_control {
        response.headers_mut().set("Cache-Control", value)?;
    }
    Ok(response)
}

async fn get_avatar(req: Request, ctx: RouteContext<()>) -> Result<Response> {
    let site = Site::from_env(&ctx.env);
    let session = session_id(&req);
    let Some(id) = owned_id(&ctx) else {
        return failure(&AppError::NotFound);
    };
    match site.owned_png(&session, &id).await {
        Ok(Some(bytes)) => png(bytes, Some("immutable")),
        Ok(None) => failure(&AppError::NotFound),
        Err(error) => failure(&error),
    }
}

async fn download(req: Request, ctx: RouteContext<()>) -> Result<Response> {
    let site = Site::from_env(&ctx.env);
    let session = session_id(&req);
    let Some(id) = owned_id(&ctx) else {
        return failure(&AppError::NotFound);
    };
    match site.owned_png(&session, &id).await {
        Ok(Some(bytes)) => {
            let mut response = png(bytes, None)?;
            response.headers_mut().set(
                "Content-Disposition",
                &format!("attachment; filename=\"{id}.png\""),
            )?;
            Ok(response)
        }
        Ok(None) => failure(&AppError::NotFound),
        Err(error) => failure(&error),
    }
}

async fn delete_avatar(req: Request, ctx: RouteContext<()>) -> Result<Response> {
    let site = Site::from_env(&ctx.env);
    let session = session_id(&req);
    let Some(id) = owned_id(&ctx) else {
        return failure(&AppError::NotFound);
    };
    let key = avatar_key(&session, &id);
    match site.object_is_live(&key).await {
        Ok(true) => {}
        Ok(false) => return failure(&AppError::NotFound),
        Err(error) => return failure(&error),
    }
    if let Err(error) = site.delete_object(&key).await {
        console_warn!("avatar object delete failed: {error}");
    }
    Response::from_json(&json!({"success": true}))
}

async fn clear_all(req: Request, ctx: RouteContext<()>) -> Result<Response> {
    let site = Site::from_env(&ctx.env);
    let session = session_id(&req);
    let index = match site.session_index(&session).await {
        Ok(index) => index,
        Err(error) => return failure(&error),
    };
    let removed = index.records.len();
    for record in &index.records {
        if let Err(error) = site.delete_object(&avatar_key(&session, &record.id)).await {
            console_warn!("avatar object delete failed: {error}");
        }
    }
    Response::from_json(&json!({"success": true, "removed": removed}))
}

async fn download_all(req: Request, ctx: RouteContext<()>) -> Result<Response> {
    let site = Site::from_env(&ctx.env);
    let session = session_id(&req);
    let ip = client_ip(req.headers());
    let index = match site.session_index(&session).await {
        Ok(index) => index,
        Err(error) => return failure(&error),
    };
    let live = index.live(Utc::now());
    if live.is_empty() {
        return failure(&AppError::ArchiveEmpty);
    }

    match site.allow("ARCHIVE_RATE_LIMITER", &ip).await {
        Ok(true) => {}
        Ok(false) => return failure(&AppError::ArchiveRateLimited),
        Err(error) => return failure(&error),
    }

    if let Err(error) = archive_admission(live.len(), site.max_subrequests()) {
        return failure(&error);
    }

    let total: u64 = live.iter().map(|record| record.bytes).sum();
    if total > MAX_ARCHIVE_BYTES {
        return failure(&AppError::ArchiveTooLarge);
    }

    let mut budget = SubrequestBudget::new(site.max_subrequests());
    if let Err(error) = budget.charge(u32::try_from(live.len()).unwrap_or(u32::MAX)) {
        return failure(&error);
    }

    let entries: Vec<ZipEntry> = live
        .iter()
        .map(|record| ZipEntry {
            key: avatar_key(&session, &record.id),
            name: format!("{}.png", record.id),
            size: record.bytes,
            created_at: record.created_at,
        })
        .collect();
    let bucket = match site.bucket() {
        Ok(bucket) => bucket,
        Err(error) => return failure(&error),
    };
    let stream = zip_stream(R2Source { bucket }, entries)
        .map_err(|error| Error::RustError(error.to_string()));
    let mut response = Response::from_stream(stream)?;
    response
        .headers_mut()
        .set("Content-Type", "application/zip")?;
    response.headers_mut().set(
        "Content-Disposition",
        "attachment; filename=\"avatars.zip\"",
    )?;
    Ok(response)
}

async fn static_file(_req: Request, ctx: RouteContext<()>) -> Result<Response> {
    let Some(path) = ctx.param("path") else {
        return not_found();
    };
    let (bytes, content_type): (&[u8], &str) = match path.as_str() {
        "style.css" => (STYLE_CSS, "text/css"),
        "app.js" | "hydrate.js" => (
            if path == "app.js" { APP_JS } else { HYDRATE_JS },
            "text/javascript",
        ),
        "favicon.ico" => (FAVICON_ICO, "image/x-icon"),
        "favicon.svg" => (FAVICON_SVG, "image/svg+xml"),
        "favicon-32.png" => (FAVICON_32, "image/png"),
        "favicon-180.png" => (FAVICON_180, "image/png"),
        _ => return not_found(),
    };
    let mut response = Response::from_bytes(bytes.to_vec())?;
    response.headers_mut().set("Content-Type", content_type)?;
    Ok(response)
}

async fn favicon(_req: Request, _ctx: RouteContext<()>) -> Result<Response> {
    let mut response = Response::from_bytes(FAVICON_ICO.to_vec())?;
    response.headers_mut().set("Content-Type", "image/x-icon")?;
    Ok(response)
}

async fn purge_expired(site: &Site) -> std::result::Result<(), AppError> {
    let bucket = site.bucket()?;
    let now = Utc::now().timestamp();
    let mut cursor: Option<String> = None;
    loop {
        let mut request = bucket
            .list()
            .prefix("avatars/")
            .include(vec![worker::Include::CustomMetadata]);
        if let Some(cursor) = &cursor {
            request = request.cursor(cursor.clone());
        }
        let listed = request.execute().await.map_err(|_| AppError::Storage)?;
        for object in listed.objects() {
            let expires = object
                .custom_metadata()
                .ok()
                .and_then(|metadata| metadata.get("expires_at").cloned())
                .and_then(|value| value.parse::<i64>().ok());
            if expires.is_some_and(|expires| expires <= now) {
                bucket
                    .delete(object.key())
                    .await
                    .map_err(|_| AppError::Storage)?;
            }
        }
        if !listed.truncated() {
            break;
        }
        cursor = listed.cursor();
        if cursor.is_none() {
            break;
        }
    }
    Ok(())
}

/// A path `:id` may address an object only when it is the uuid the generator
/// minted; any other text could try to walk out of the session prefix.
fn owned_id(ctx: &RouteContext<()>) -> Option<String> {
    let id = ctx.param("id")?;
    uuid::Uuid::parse_str(id).ok().map(|_| id.clone())
}

/// An object is expired once its `expires_at` metadata is in the past; the
/// cron deletes it, the read path just stops serving it.
fn expired(object: &Object) -> bool {
    object
        .custom_metadata()
        .ok()
        .and_then(|metadata| metadata.get(META_EXPIRES_AT).cloned())
        .and_then(|value| value.parse::<i64>().ok())
        .is_some_and(|expires| expires <= Utc::now().timestamp())
}

fn preview_key(set: RoboSet, background: Background, size: u32) -> String {
    format!(
        "preview/{}-{}-{size}.png",
        set.as_str(),
        background.as_str()
    )
}

fn session_id(req: &Request) -> String {
    let cookie = req.headers().get("Cookie").ok().flatten();
    cookie_value(cookie.as_deref(), SESSION_COOKIE)
        // The id becomes a key prefix: a value that is not hex is replaced
        // instead of being used to address another session's objects.
        .filter(|value| valid_session(value))
        .unwrap_or_else(random_base_seed)
}

fn language(req: &Request) -> Lang {
    Lang::parse(
        &cookie_value(
            req.headers().get("Cookie").ok().flatten().as_deref(),
            LANG_COOKIE,
        )
        .unwrap_or_else(|| "pt-br".to_string()),
    )
}

fn client_ip(headers: &Headers) -> String {
    headers
        .get("CF-Connecting-IP")
        .ok()
        .flatten()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "unknown".to_string())
}

fn failure(error: &AppError) -> Result<Response> {
    let mut response = Response::from_json(&error.json_value())?.with_status(error.status());
    if matches!(error, AppError::StorageUnavailable) {
        response.headers_mut().set("Retry-After", "1")?;
    }
    Ok(response)
}

fn not_found() -> Result<Response> {
    Response::error("not found", 404)
}

fn secure(response: &mut Response) {
    fn set(response: &mut Response, name: &str, value: &str) {
        if let Err(error) = response.headers_mut().set(name, value) {
            console_error!("security header {name}: {error}");
        }
    }
    set(
        response,
        "Content-Security-Policy",
        "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'self'; form-action 'self'",
    );
    set(
        response,
        "Strict-Transport-Security",
        "max-age=31536000; includeSubDomains; preload",
    );
    set(response, "X-Content-Type-Options", "nosniff");
    set(response, "Referrer-Policy", "same-origin");
    set(response, "X-Frame-Options", "DENY");
    set(
        response,
        "Permissions-Policy",
        "accelerometer=(), camera=(), geolocation=(), gyroscope=(), magnetometer=(), microphone=(), payment=(), usb=()",
    );
}

/// Keeps the session TTL helper honest: the cookie and a record share the same
/// ceiling, and a test pins it.
const _: () = assert!(MAX_TTL_DAYS == 7);
const _: () = assert!(MAX_TTL_DAYS * 24 * 60 * 60 == 604_800);
