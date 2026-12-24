//! The HTTP contract of the generator, independent of the runtime.
//!
//! Every bound, message and seed derivation here matches
//! `crates/avatar-generator/src/models.rs` of the Axum deployment. The
//! acceptance checklist compares the two surfaces, so
//! a change in one without the other is a defect.

use chrono::{DateTime, Duration as ChronoDuration, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

pub const MIN_COUNT: u32 = 1;
pub const MAX_COUNT: u32 = 50;
pub const VALID_SIZES: [u32; 9] = [50, 100, 200, 300, 400, 500, 640, 800, 1024];
pub const DEFAULT_TTL_DAYS: i64 = 1;
pub const MAX_TTL_DAYS: i64 = 7;
pub const MAX_SEED_LEN: usize = 128;
pub const MAX_SESSION_AVATARS: usize = 100;
pub const MAX_ARCHIVE_BYTES: u64 = 100 * 1024 * 1024;
pub const MAX_AVATAR_BYTES: usize = 5 * 1024 * 1024;

/// Hard ceiling on upstream requests waiting for a response in one invocation.
/// Cloudflare documents six simultaneous connections; a batch above this has to
/// go out in waves.
pub const MAX_UPSTREAM_CONCURRENCY: usize = 6;
/// Default of the `MAX_SUBREQUESTS` binding: Workers Paid allows 10,000.
pub const DEFAULT_MAX_SUBREQUESTS: u32 = 10_000;
/// Workers Free allows 50 subrequests per invocation.
pub const FREE_MAX_SUBREQUESTS: u32 = 50;
/// Largest batch a Free invocation can pay for: every avatar costs one fetch
/// plus one R2 put, so `count × 2` has to fit the 50-subrequest budget.
pub const FREE_MAX_BATCH: u32 = FREE_MAX_SUBREQUESTS / 2;

pub const PREVIEW_MIN_SIZE: u32 = 16;
pub const PREVIEW_MAX_SIZE: u32 = 1024;
pub const PREVIEW_DEFAULT_SIZE: u32 = 300;
pub const PREVIEW_SEED: &str = "avatar-preview";

/// Object metadata keys: the record itself plus the two fields the cron needs
/// to expire objects without parsing it.
pub const META_RECORD: &str = "record";
pub const META_EXPIRES_AT: &str = "expires_at";
pub const META_SESSION: &str = "session";
pub const META_BYTES: &str = "bytes";

/// A session id becomes an R2 key prefix, so only characters that cannot
/// change that prefix are accepted: hex and the uuid separator.
#[must_use]
pub fn valid_session(value: &str) -> bool {
    (8..=64).contains(&value.len()) && value.chars().all(|ch| ch.is_ascii_hexdigit() || ch == '-')
}

/// Every object of a session lives under this listing prefix; the session view
/// is one `list` on it, not a separate index document.
#[must_use]
pub fn session_prefix(session: &str) -> String {
    format!("avatars/{session}/")
}

/// The object key for one avatar. The session is part of the key, so ownership
/// is answered by the prefix and no per-object lookup document is needed.
#[must_use]
pub fn avatar_key(session: &str, id: &str) -> String {
    format!("{}{id}.png", session_prefix(session))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RoboSet {
    #[serde(rename = "set1")]
    Set1,
    #[serde(rename = "set2")]
    Set2,
    #[serde(rename = "set3")]
    Set3,
    #[serde(rename = "set4")]
    Set4,
    #[serde(rename = "set5")]
    Set5,
}

impl RoboSet {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Set1 => "set1",
            Self::Set2 => "set2",
            Self::Set3 => "set3",
            Self::Set4 => "set4",
            Self::Set5 => "set5",
        }
    }

    /// Parses a set code (`set1`..`set5` or `1`..`5`).
    ///
    /// # Errors
    ///
    /// Returns [`ParseError::Set`] for any other value.
    pub fn parse(value: &str) -> Result<Self, ParseError> {
        match value {
            "set1" | "1" => Ok(Self::Set1),
            "set2" | "2" => Ok(Self::Set2),
            "set3" | "3" => Ok(Self::Set3),
            "set4" | "4" => Ok(Self::Set4),
            "set5" | "5" => Ok(Self::Set5),
            other => Err(ParseError::Set(other.to_string())),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Background {
    #[serde(rename = "bg1")]
    Bg1,
    #[serde(rename = "bg2")]
    Bg2,
    #[serde(rename = "none")]
    None,
}

impl Background {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Bg1 => "bg1",
            Self::Bg2 => "bg2",
            Self::None => "none",
        }
    }

    #[must_use]
    pub const fn upstream_param(self) -> Option<&'static str> {
        match self {
            Self::Bg1 => Some("bg1"),
            Self::Bg2 => Some("bg2"),
            Self::None => None,
        }
    }

    /// Parses a background code (`bg1`, `bg2`, `none` or empty).
    ///
    /// # Errors
    ///
    /// Returns [`ParseError::Background`] for any other value.
    pub fn parse(value: &str) -> Result<Self, ParseError> {
        match value {
            "bg1" => Ok(Self::Bg1),
            "bg2" => Ok(Self::Bg2),
            "none" | "" => Ok(Self::None),
            other => Err(ParseError::Background(other.to_string())),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AvatarOptions {
    pub set: RoboSet,
    pub background: Background,
    pub size: u32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GenerateRequest {
    pub count: u32,
    #[serde(default)]
    pub seed: Option<String>,
    pub set: String,
    pub background: String,
    pub size: u32,
    #[serde(default)]
    pub ttl_days: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct ValidatedRequest {
    pub count: u32,
    pub seed: Option<String>,
    pub options: AvatarOptions,
    pub ttl_days: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ParseError {
    #[error("invalid set '{0}', expected set1..set5")]
    Set(String),
    #[error("invalid background '{0}', expected bg1, bg2 or none")]
    Background(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ValidationError {
    #[error("count must be between {MIN_COUNT} and {MAX_COUNT}")]
    Count,
    #[error("invalid size {size}, allowed: {VALID_SIZES:?}")]
    Size { size: u32 },
    #[error("seed must be at most {MAX_SEED_LEN} characters")]
    SeedTooLong,
    #[error("ttl_days must be between 1 and {MAX_TTL_DAYS}")]
    TtlDays,
    #[error(transparent)]
    Parse(#[from] ParseError),
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PreviewQueryError {
    #[error(transparent)]
    Parse(#[from] ParseError),
    #[error("invalid size {size}, allowed: {min}..={max}")]
    Size { size: u32, min: u32, max: u32 },
}

/// Validates the live preview size range.
///
/// # Errors
///
/// Returns [`PreviewQueryError::Size`] when `size` is outside
/// `PREVIEW_MIN_SIZE..=PREVIEW_MAX_SIZE`.
pub fn validate_preview_size(size: u32) -> Result<u32, PreviewQueryError> {
    if (PREVIEW_MIN_SIZE..=PREVIEW_MAX_SIZE).contains(&size) {
        Ok(size)
    } else {
        Err(PreviewQueryError::Size {
            size,
            min: PREVIEW_MIN_SIZE,
            max: PREVIEW_MAX_SIZE,
        })
    }
}

/// Validates a generation payload against the shared bounds.
///
/// # Errors
///
/// Returns [`ValidationError`] for an out-of-range count, unknown set or
/// background, a size outside [`VALID_SIZES`], a seed longer than
/// [`MAX_SEED_LEN`] characters, or a TTL outside `1..=MAX_TTL_DAYS`.
pub fn validate_generate_request(
    req: &GenerateRequest,
    default_ttl_days: i64,
) -> Result<ValidatedRequest, ValidationError> {
    if !(MIN_COUNT..=MAX_COUNT).contains(&req.count) {
        return Err(ValidationError::Count);
    }

    let set = RoboSet::parse(&req.set)?;
    let background = Background::parse(&req.background)?;

    if !VALID_SIZES.contains(&req.size) {
        return Err(ValidationError::Size { size: req.size });
    }

    let seed = req.seed.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if let Some(seed) = seed
        && seed.chars().count() > MAX_SEED_LEN
    {
        return Err(ValidationError::SeedTooLong);
    }

    let ttl_days = req.ttl_days.map_or(default_ttl_days, i64::from);
    if !(1..=MAX_TTL_DAYS).contains(&ttl_days) {
        return Err(ValidationError::TtlDays);
    }

    Ok(ValidatedRequest {
        count: req.count,
        seed: seed.map(str::to_owned),
        options: AvatarOptions {
            set,
            background,
            size: req.size,
        },
        ttl_days,
    })
}

#[must_use]
pub fn random_base_seed() -> String {
    uuid::Uuid::now_v7().to_string()
}

#[must_use]
pub fn derive_seed(base: &str, index: u32) -> String {
    let mut hasher = Sha256::new();
    hasher.update(base.as_bytes());
    hasher.update(b"-");
    hasher.update(index.to_string().as_bytes());
    hex::encode(hasher.finalize())
}

/// One gallery card. The field names and the RFC 3339 expiry are the JSON
/// contract of `POST /generate` and of the page props.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AvatarView {
    pub id: String,
    pub seed: String,
    pub seed_short: String,
    pub set: String,
    pub background: String,
    pub size: u32,
    pub expires_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AvatarRecord {
    pub id: String,
    pub seed: String,
    pub options: AvatarOptions,
    #[serde(with = "chrono::serde::ts_seconds")]
    pub created_at: DateTime<Utc>,
    #[serde(with = "chrono::serde::ts_seconds")]
    pub expires_at: DateTime<Utc>,
    #[serde(default)]
    pub bytes: u64,
    pub session_id: String,
}

impl AvatarRecord {
    #[must_use]
    pub fn new(
        seed: String,
        options: AvatarOptions,
        session_id: String,
        ttl_days: i64,
        bytes: u64,
    ) -> Self {
        let now = Utc::now();
        Self {
            id: uuid::Uuid::now_v7().to_string(),
            seed,
            options,
            created_at: now,
            expires_at: now + ChronoDuration::days(ttl_days),
            bytes,
            session_id,
        }
    }

    #[must_use]
    pub fn view(&self) -> AvatarView {
        AvatarView {
            id: self.id.clone(),
            seed: self.seed.clone(),
            seed_short: self.seed.chars().take(16).collect(),
            set: self.options.set.as_str().to_string(),
            background: self.options.background.as_str().to_string(),
            size: self.options.size,
            expires_at: self.expires_at.to_rfc3339_opts(SecondsFormat::Secs, true),
        }
    }

    #[must_use]
    pub fn is_live(&self, now: DateTime<Utc>) -> bool {
        self.expires_at > now
    }

    /// Custom metadata written with the PNG. The record travels with the
    /// object, so the session view is derived from R2 instead of a second
    /// store that would have to be written on every generate.
    #[must_use]
    pub fn metadata(&self) -> Option<std::collections::HashMap<String, String>> {
        let record = serde_json::to_string(self).ok()?;
        Some(std::collections::HashMap::from([
            (META_RECORD.to_string(), record),
            (
                META_EXPIRES_AT.to_string(),
                self.expires_at.timestamp().to_string(),
            ),
            (META_SESSION.to_string(), self.session_id.clone()),
            (META_BYTES.to_string(), self.bytes.to_string()),
        ]))
    }

    /// Reads a record back from object metadata. An object written by an older
    /// version (no `record` entry) yields `None` and stays invisible instead of
    /// failing the listing.
    #[must_use]
    pub fn from_metadata(metadata: &std::collections::HashMap<String, String>) -> Option<Self> {
        serde_json::from_str(metadata.get(META_RECORD)?).ok()
    }
}

#[derive(Debug, Serialize)]
pub struct GenerateResponse {
    pub count: usize,
    pub avatars: Vec<AvatarView>,
}

/// The per-session view, derived from the PNG objects themselves.
///
/// It is capped at `MAX_SESSION_AVATARS`, so a page load reads at most a
/// hundred records, never a global index, and nothing else has to be written
/// beside the PNG.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SessionIndex {
    pub records: Vec<AvatarRecord>,
}

impl SessionIndex {
    /// Builds the view from what R2 lists under one session prefix: expired
    /// records dropped, newest first.
    #[must_use]
    pub fn from_records(records: Vec<AvatarRecord>, now: DateTime<Utc>) -> Self {
        let mut index = Self { records };
        index.prune(now);
        index
    }

    /// Refuses a batch that would push the session over the cap, before any
    /// render or write happens.
    ///
    /// # Errors
    ///
    /// Returns [`AppError::SessionFull`] when the cap would be exceeded.
    pub const fn admit(&self, requested: u32) -> Result<(), AppError> {
        if self.records.len() + requested as usize > MAX_SESSION_AVATARS {
            return Err(AppError::SessionFull);
        }
        Ok(())
    }
    #[must_use]
    pub fn live(&self, now: DateTime<Utc>) -> Vec<AvatarRecord> {
        let mut live: Vec<AvatarRecord> = self
            .records
            .iter()
            .filter(|record| record.is_live(now))
            .cloned()
            .collect();
        live.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| b.id.cmp(&a.id))
        });
        live
    }

    /// Prunes expired records and keeps the newest `MAX_SESSION_AVATARS`
    /// records in view order. Returns how many records were dropped.
    pub fn prune(&mut self, now: DateTime<Utc>) -> usize {
        let before = self.records.len();
        let mut live = self.live(now);
        live.truncate(MAX_SESSION_AVATARS);
        self.records = live;
        before - self.records.len()
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.records.is_empty()
    }
}

/// Why a request ended without a successful response. The status and the
/// message are the HTTP contract; a binding failure never turns into a bare
/// 500 when a typed answer exists.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AppError {
    #[error("{0}")]
    Validation(String),
    #[error("invalid request body")]
    InvalidBody,
    #[error("rate limit exceeded")]
    RateLimited,
    #[error("archive rate limit exceeded")]
    ArchiveRateLimited,
    #[error("session would exceed the maximum avatar cap")]
    SessionFull,
    #[error("batch needs {needed} subrequests but the invocation budget is {limit}")]
    BudgetExceeded { needed: u32, limit: u32 },
    #[error("archive holds {cap} avatars at most in one invocation")]
    ArchiveOverCap { cap: u32 },
    #[error("archive too large")]
    ArchiveTooLarge,
    #[error("no avatars in this session")]
    ArchiveEmpty,
    #[error("no avatars could be generated")]
    UpstreamFailed,
    #[error("avatar renderer misconfigured")]
    Misconfigured,
    #[error("preview unavailable")]
    PreviewUnavailable,
    #[error("avatar not found")]
    NotFound,
    #[error("storage failure")]
    Storage,
    #[error("storage temporarily unavailable")]
    StorageUnavailable,
}

impl AppError {
    #[must_use]
    pub const fn status(&self) -> u16 {
        match self {
            Self::Validation(_) | Self::InvalidBody | Self::SessionFull => 400,
            Self::RateLimited | Self::ArchiveRateLimited => 429,
            Self::BudgetExceeded { .. }
            | Self::ArchiveOverCap { .. }
            | Self::StorageUnavailable => 503,
            Self::ArchiveTooLarge => 422,
            Self::ArchiveEmpty | Self::NotFound => 404,
            Self::UpstreamFailed | Self::PreviewUnavailable => 502,
            Self::Misconfigured | Self::Storage => 500,
        }
    }

    /// The JSON body is `{"error": "<message>"}` on every route that answers
    /// JSON. An error the page has to tell apart from every other failure also
    /// carries a stable `code` and the numbers behind it, so the client never
    /// matches on message text.
    #[must_use]
    pub fn json_value(&self) -> serde_json::Value {
        match self {
            Self::ArchiveOverCap { cap } => serde_json::json!({
                "error": self.to_string(),
                "code": "archive_over_cap",
                "cap": cap,
            }),
            other => serde_json::json!({ "error": other.to_string() }),
        }
    }

    #[must_use]
    pub fn json_body(&self) -> String {
        self.json_value().to_string()
    }
}

/// The archive stream pays one subrequest per stored PNG, so one invocation
/// can carry at most `budget` entries.
///
/// Refused before the first R2 read, with the cap the page needs to explain
/// the limit.
///
/// # Errors
///
/// Returns [`AppError::ArchiveOverCap`] when `count` exceeds `budget`.
pub const fn archive_admission(count: usize, budget: u32) -> Result<(), AppError> {
    if count > budget as usize {
        return Err(AppError::ArchiveOverCap { cap: budget });
    }
    Ok(())
}

/// Builds the renderer URL from parsed parts, percent-encoding the seed.
///
/// # Errors
///
/// Returns [`UpstreamUrlError::InvalidBase`] when `base` is not an absolute
/// URL or cannot carry path segments.
pub fn avatar_url(
    base: &str,
    seed: &str,
    options: &AvatarOptions,
) -> Result<String, UpstreamUrlError> {
    let mut url =
        url::Url::parse(base).map_err(|e| UpstreamUrlError::InvalidBase(e.to_string()))?;
    url.path_segments_mut()
        .map_err(|()| UpstreamUrlError::InvalidBase(format!("{base} cannot have a path")))?
        .pop_if_empty()
        .push(seed);
    let size = format!("{}x{}", options.size, options.size);
    url.query_pairs_mut()
        .append_pair("set", options.set.as_str())
        .append_pair("size", &size);
    if let Some(bg) = options.background.upstream_param() {
        url.query_pairs_mut().append_pair("bgset", bg);
    }
    Ok(url.to_string())
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum UpstreamUrlError {
    #[error("invalid upstream base url: {0}")]
    InvalidBase(String),
}

#[must_use]
pub fn is_png(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A])
}

/// Reads one named cookie. Empty values count as absent, same as the Axum app.
#[must_use]
pub fn cookie_value(cookie_header: Option<&str>, name: &str) -> Option<String> {
    let header = cookie_header?;
    header.split(';').find_map(|pair| {
        let (key, value) = pair.trim().split_once('=')?;
        let value = value.trim();
        (key.trim() == name && !value.is_empty()).then(|| value.to_string())
    })
}

#[must_use]
pub fn session_cookie(session: &str) -> String {
    format!(
        "avatar_session_id={session}; Path=/; HttpOnly; Secure; SameSite=Lax; Max-Age={}",
        MAX_TTL_DAYS * 24 * 60 * 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_request() -> GenerateRequest {
        GenerateRequest {
            count: 3,
            seed: Some("hello".into()),
            set: "set2".into(),
            background: "bg1".into(),
            size: 200,
            ttl_days: None,
        }
    }

    #[test]
    fn validate_accepts_well_formed_request() {
        let validated = validate_generate_request(&base_request(), DEFAULT_TTL_DAYS).unwrap();
        assert_eq!(validated.count, 3);
        assert_eq!(validated.options.set, RoboSet::Set2);
        assert_eq!(validated.options.background, Background::Bg1);
        assert_eq!(validated.options.size, 200);
        assert_eq!(validated.ttl_days, 1);
        assert_eq!(validated.seed.as_deref(), Some("hello"));
    }

    #[test]
    fn validate_rejects_every_out_of_contract_value() {
        let mut req = base_request();
        req.count = 0;
        assert_eq!(
            validate_generate_request(&req, DEFAULT_TTL_DAYS)
                .unwrap_err()
                .to_string(),
            "count must be between 1 and 50"
        );

        let mut req = base_request();
        req.count = 51;
        assert!(validate_generate_request(&req, DEFAULT_TTL_DAYS).is_err());

        let mut req = base_request();
        req.set = "set9".into();
        assert_eq!(
            validate_generate_request(&req, DEFAULT_TTL_DAYS)
                .unwrap_err()
                .to_string(),
            "invalid set 'set9', expected set1..set5"
        );

        let mut req = base_request();
        req.background = "bg9".into();
        assert!(validate_generate_request(&req, DEFAULT_TTL_DAYS).is_err());

        let mut req = base_request();
        req.size = 123;
        assert!(validate_generate_request(&req, DEFAULT_TTL_DAYS).is_err());

        let mut req = base_request();
        req.seed = Some("ç".repeat(MAX_SEED_LEN + 1));
        assert_eq!(
            validate_generate_request(&req, DEFAULT_TTL_DAYS)
                .unwrap_err()
                .to_string(),
            "seed must be at most 128 characters"
        );

        let mut req = base_request();
        req.ttl_days = Some(8);
        assert_eq!(
            validate_generate_request(&req, DEFAULT_TTL_DAYS)
                .unwrap_err()
                .to_string(),
            "ttl_days must be between 1 and 7"
        );
    }

    #[test]
    fn blank_seed_is_random_and_seed_length_counts_characters() {
        let mut req = base_request();
        req.seed = Some("   ".into());
        assert!(
            validate_generate_request(&req, DEFAULT_TTL_DAYS)
                .unwrap()
                .seed
                .is_none()
        );

        let mut req = base_request();
        req.seed = Some("ç".repeat(MAX_SEED_LEN));
        assert!(validate_generate_request(&req, DEFAULT_TTL_DAYS).is_ok());
    }

    #[test]
    fn derive_seed_matches_the_axum_deployment() {
        assert_eq!(
            derive_seed("hello", 0),
            "15f74e91b37dec331de6d542aa2dd64382cc7f95e66deb3d01fb772f21d6ddf5"
        );
        assert_eq!(derive_seed("seed", 7).len(), 64);
        assert_ne!(derive_seed("seed", 7), derive_seed("seed", 8));
    }

    #[test]
    fn preview_size_bounds_are_typed() {
        assert_eq!(validate_preview_size(16).unwrap(), 16);
        assert_eq!(validate_preview_size(1024).unwrap(), 1024);
        assert_eq!(
            validate_preview_size(15).unwrap_err().to_string(),
            "invalid size 15, allowed: 16..=1024"
        );
    }

    #[test]
    fn upstream_url_matches_the_axum_deployment() {
        let options = AvatarOptions {
            set: RoboSet::Set3,
            background: Background::Bg1,
            size: 300,
        };
        assert_eq!(
            avatar_url("https://robohash.org/", "abcdef", &options).unwrap(),
            "https://robohash.org/abcdef?set=set3&size=300x300&bgset=bg1"
        );
        assert_eq!(
            avatar_url(
                "https://robohash.org",
                "a/../b?c d",
                &AvatarOptions {
                    set: RoboSet::Set1,
                    background: Background::None,
                    size: 50,
                }
            )
            .unwrap(),
            "https://robohash.org/a%2F..%2Fb%3Fc%20d?set=set1&size=50x50"
        );
        assert!(avatar_url("not a url", "abc", &options).is_err());
        assert!(avatar_url("mailto:ops@example.com", "abc", &options).is_err());
    }

    #[test]
    fn cookies_are_parsed_like_the_axum_deployment() {
        assert_eq!(
            cookie_value(Some("a=1; avatar_session_id=abc; lang=en"), "lang").as_deref(),
            Some("en")
        );
        assert_eq!(
            cookie_value(Some("avatar_session_id="), "avatar_session_id"),
            None
        );
        assert_eq!(cookie_value(None, "lang"), None);
        assert_eq!(
            session_cookie("abc"),
            "avatar_session_id=abc; Path=/; HttpOnly; Secure; SameSite=Lax; Max-Age=604800"
        );
    }

    #[test]
    fn session_index_prunes_expired_keeps_order_and_caps_at_one_hundred() {
        let now = Utc::now();
        let mut index = SessionIndex::default();
        for i in 0..105 {
            let mut record = AvatarRecord::new(
                format!("seed-{i}"),
                AvatarOptions {
                    set: RoboSet::Set1,
                    background: Background::None,
                    size: 50,
                },
                "s".into(),
                1,
                10,
            );
            record.created_at = now - ChronoDuration::seconds(i64::from(i));
            record.expires_at = now + ChronoDuration::days(1);
            index.records.push(record);
        }
        index.records.push({
            let mut expired = AvatarRecord::new(
                "gone".into(),
                AvatarOptions {
                    set: RoboSet::Set1,
                    background: Background::None,
                    size: 50,
                },
                "s".into(),
                1,
                10,
            );
            expired.expires_at = now - ChronoDuration::seconds(1);
            expired
        });

        let dropped = index.prune(now);
        assert_eq!(index.records.len(), MAX_SESSION_AVATARS);
        assert_eq!(dropped, 6);
        assert_eq!(index.records[0].seed, "seed-0");
        assert!(index.records.iter().all(|r| r.seed != "gone"));
        assert_eq!(index.live(now)[0].seed, "seed-0");
    }

    #[test]
    fn record_view_keeps_the_json_contract() {
        let record = AvatarRecord::new(
            "0123456789abcdefghij".into(),
            AvatarOptions {
                set: RoboSet::Set1,
                background: Background::Bg2,
                size: 50,
            },
            "s".into(),
            1,
            10,
        );
        let view = record.view();
        assert_eq!(view.seed_short, "0123456789abcdef");
        assert_eq!(view.set, "set1");
        assert_eq!(view.background, "bg2");
        assert!(view.expires_at.ends_with('Z'));
        assert_eq!(view.expires_at.len(), 20);
    }

    #[test]
    fn app_error_statuses_never_use_a_bare_500_for_limits() {
        assert_eq!(
            AppError::BudgetExceeded {
                needed: 100,
                limit: 50
            }
            .status(),
            503
        );
        assert_eq!(AppError::Validation("x".into()).status(), 400);
        assert_eq!(AppError::SessionFull.status(), 400);
        assert_eq!(AppError::RateLimited.status(), 429);
        assert_eq!(AppError::ArchiveTooLarge.status(), 422);
        assert_eq!(AppError::NotFound.status(), 404);
        assert_eq!(AppError::UpstreamFailed.status(), 502);
        assert_eq!(AppError::Misconfigured.status(), 500);
        assert_eq!(AppError::Storage.status(), 500);
        assert_eq!(AppError::StorageUnavailable.status(), 503);
        assert!(
            AppError::Validation("bad".into())
                .json_body()
                .contains("\"error\":\"bad\"")
        );
    }

    #[test]
    fn archive_over_cap_is_a_typed_503_with_the_cap() {
        let error = AppError::ArchiveOverCap { cap: 50 };
        assert_eq!(error.status(), 503);
        let body = error.json_value();
        assert_eq!(body["code"], "archive_over_cap");
        assert_eq!(body["cap"], 50);
    }

    #[test]
    fn archive_admission_refuses_the_entry_above_the_budget() {
        assert_eq!(archive_admission(50, 50), Ok(()));
        assert_eq!(
            archive_admission(51, 50),
            Err(AppError::ArchiveOverCap { cap: 50 })
        );
    }

    #[test]
    fn png_signature_is_the_only_accepted_image() {
        assert!(is_png(b"\x89PNG\r\n\x1a\nrest"));
        assert!(!is_png(b"<html>"));
        assert!(!is_png(b""));
    }

    fn record(seed: &str, session: &str, bytes: u64) -> AvatarRecord {
        AvatarRecord::new(
            seed.into(),
            AvatarOptions {
                set: RoboSet::Set2,
                background: Background::Bg1,
                size: 300,
            },
            session.into(),
            1,
            bytes,
        )
    }

    #[test]
    fn record_metadata_round_trips_through_r2() {
        let original = record(
            "0123456789abcdef",
            "0f8fad5b-d9cb-469f-a165-70867728950e",
            48123,
        );
        let metadata = original.metadata().expect("metadata");
        assert_eq!(
            metadata.get(META_SESSION).map(String::as_str),
            Some(original.session_id.as_str())
        );
        assert_eq!(
            metadata.get(META_EXPIRES_AT).map(String::as_str),
            Some(original.expires_at.timestamp().to_string().as_str())
        );
        let parsed = AvatarRecord::from_metadata(&metadata).expect("record");
        assert_eq!(parsed.id, original.id);
        assert_eq!(parsed.seed, original.seed);
        assert_eq!(parsed.options, original.options);
        assert_eq!(parsed.session_id, original.session_id);
        assert_eq!(parsed.bytes, 48123);
        // The record travels as JSON with `ts_seconds`, so the round trip keeps
        // whole seconds, which is the precision the view and the sort use.
        assert_eq!(
            parsed.created_at.timestamp(),
            original.created_at.timestamp()
        );
        assert_eq!(
            parsed.expires_at.timestamp(),
            original.expires_at.timestamp()
        );
    }

    #[test]
    fn an_object_without_a_record_stays_out_of_the_session_view() {
        let mut legacy = std::collections::HashMap::new();
        legacy.insert("expires_at".to_string(), "1".to_string());
        legacy.insert("session".to_string(), "0f8fad5b".to_string());
        assert!(AvatarRecord::from_metadata(&legacy).is_none());
    }

    #[test]
    fn object_keys_stay_inside_the_session_prefix() {
        let session = "0f8fad5b-d9cb-469f-a165-70867728950e";
        assert_eq!(
            avatar_key(session, "01931f4c-0000-7000-8000-000000000000"),
            format!("avatars/{session}/01931f4c-0000-7000-8000-000000000000.png")
        );
        assert!(avatar_key(session, "01931f4c").starts_with(&session_prefix(session)));
        for hostile in ["../", "a/b", "..", "", "0f8fad5b/../x", "0f8fad5b%2F.."] {
            assert!(!valid_session(hostile), "{hostile}");
        }
        assert!(valid_session(session));
        assert!(valid_session("0123456789abcdef"));
    }

    #[test]
    fn a_session_admits_batches_until_the_cap() {
        let now = Utc::now();
        let mut index = SessionIndex::default();
        assert!(
            index
                .admit(u32::try_from(MAX_SESSION_AVATARS).unwrap())
                .is_ok()
        );
        for i in 0..MAX_SESSION_AVATARS {
            index.records.push(record(&format!("seed-{i}"), "s", 1));
        }
        assert!(index.admit(0).is_ok());
        assert_eq!(index.admit(1), Err(AppError::SessionFull));
        let built = SessionIndex::from_records(index.records.clone(), now);
        assert_eq!(built.records.len(), MAX_SESSION_AVATARS);
    }
}
