use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

pub use avatar_leptos::AvatarView;

pub const MIN_COUNT: u32 = 1;
pub const MAX_COUNT: u32 = 50;
pub const VALID_SIZES: [u32; 9] = [50, 100, 200, 300, 400, 500, 640, 800, 1024];
pub const DEFAULT_TTL_DAYS: i64 = 1;
pub const MAX_TTL_DAYS: i64 = 7;
pub const MAX_SEED_LEN: usize = 128;
pub const MAX_SESSION_AVATARS: usize = 100;
pub const MAX_TOTAL_AVATARS: usize = 10_000;
pub const MAX_TOTAL_BYTES: u64 = 1024 * 1024 * 1024;
pub const MAX_ARCHIVE_BYTES: usize = 100 * 1024 * 1024;

/// Bounds and default for a live preview, which takes any square size the
/// renderer supports instead of the fixed avatar list.
pub const PREVIEW_MIN_SIZE: u32 = 16;
pub const PREVIEW_MAX_SIZE: u32 = 1024;
pub const PREVIEW_DEFAULT_SIZE: u32 = 300;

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

/// Why a query or request value was rejected. Messages are part of the HTTP
/// contract: the JSON body is `{"error": "<Display>"}`.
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

/// Why a live preview was rejected. The handler answers 400 with the Display
/// text, exactly like the generation endpoints do with `ValidationError`.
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
    if let Some(seed) = seed {
        if seed.chars().count() > MAX_SEED_LEN {
            return Err(ValidationError::SeedTooLong);
        }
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AvatarRecord {
    pub id: String,
    pub seed: String,
    pub options: AvatarOptions,
    #[serde(with = "chrono::serde::ts_seconds")]
    pub created_at: DateTime<Utc>,
    #[serde(with = "chrono::serde::ts_seconds")]
    pub expires_at: DateTime<Utc>,
    /// PNG size on disk, so the store can enforce the global byte ceiling
    /// without stat-ing every file on each write. Absent in indexes written
    /// before the field existed; a zero is corrected on the next save.
    #[serde(default)]
    pub bytes: u64,
    pub session_id: String,
}

impl AvatarRecord {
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
}

#[derive(Debug, Serialize)]
pub struct GenerateResponse {
    pub count: usize,
    pub avatars: Vec<AvatarView>,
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
        let req = base_request();
        let validated = validate_generate_request(&req, DEFAULT_TTL_DAYS).unwrap();
        assert_eq!(validated.count, 3);
        assert_eq!(validated.options.set, RoboSet::Set2);
        assert_eq!(validated.options.background, Background::Bg1);
        assert_eq!(validated.options.size, 200);
        assert_eq!(validated.ttl_days, 1);
        assert_eq!(validated.seed.as_deref(), Some("hello"));
    }

    #[test]
    fn validate_applies_default_ttl_when_absent() {
        let mut req = base_request();
        req.ttl_days = None;
        let validated = validate_generate_request(&req, 7).unwrap();
        assert_eq!(validated.ttl_days, 7);
    }

    #[test]
    fn validate_rejects_out_of_range_count() {
        for count in [0, 51] {
            let mut req = base_request();
            req.count = count;
            assert!(validate_generate_request(&req, DEFAULT_TTL_DAYS).is_err());
        }
    }

    #[test]
    fn validate_rejects_unknown_set_and_background() {
        let mut req = base_request();
        req.set = "set9".into();
        assert!(validate_generate_request(&req, DEFAULT_TTL_DAYS).is_err());

        let mut req = base_request();
        req.background = "rainbow".into();
        assert!(validate_generate_request(&req, DEFAULT_TTL_DAYS).is_err());
    }

    #[test]
    fn validate_rejects_unknown_size() {
        let mut req = base_request();
        req.size = 123;
        assert!(validate_generate_request(&req, DEFAULT_TTL_DAYS).is_err());
    }

    #[test]
    fn preview_size_bounds_are_typed() {
        assert_eq!(validate_preview_size(PREVIEW_MIN_SIZE).unwrap(), 16);
        assert_eq!(validate_preview_size(PREVIEW_MAX_SIZE).unwrap(), 1024);

        for size in [PREVIEW_MIN_SIZE - 1, PREVIEW_MAX_SIZE + 1] {
            let error = validate_preview_size(size).unwrap_err();
            assert_eq!(
                error,
                PreviewQueryError::Size {
                    size,
                    min: PREVIEW_MIN_SIZE,
                    max: PREVIEW_MAX_SIZE,
                }
            );
            assert_eq!(
                error.to_string(),
                format!("invalid size {size}, allowed: 16..=1024")
            );
        }
    }

    #[test]
    fn preview_error_keeps_the_parse_message() {
        let error = PreviewQueryError::from(ParseError::Set("set9".into()));
        assert_eq!(error.to_string(), "invalid set 'set9', expected set1..set5");
    }

    #[test]
    fn validate_clamps_ttl_bounds() {
        let mut req = base_request();
        req.ttl_days = Some(0);
        assert!(validate_generate_request(&req, DEFAULT_TTL_DAYS).is_err());

        let mut req = base_request();
        req.ttl_days = Some(u32::try_from(MAX_TTL_DAYS).unwrap() + 1);
        assert!(validate_generate_request(&req, DEFAULT_TTL_DAYS).is_err());
    }

    #[test]
    fn validate_keeps_the_ttl_ceiling_at_one_week() {
        let mut req = base_request();
        req.ttl_days = Some(u32::try_from(MAX_TTL_DAYS).unwrap());
        let validated = validate_generate_request(&req, DEFAULT_TTL_DAYS).unwrap();
        assert_eq!(validated.ttl_days, 7);

        let mut req = base_request();
        req.ttl_days = Some(30);
        assert_eq!(
            validate_generate_request(&req, DEFAULT_TTL_DAYS).unwrap_err(),
            ValidationError::TtlDays
        );
    }

    #[test]
    fn validate_treats_blank_seed_as_random() {
        let mut req = base_request();
        req.seed = Some("   ".into());
        let validated = validate_generate_request(&req, DEFAULT_TTL_DAYS).unwrap();
        assert!(validated.seed.is_none());
    }

    #[test]
    fn validate_counts_seed_characters_not_bytes() {
        let mut req = base_request();
        req.seed = Some("ç".repeat(MAX_SEED_LEN));
        let validated = validate_generate_request(&req, DEFAULT_TTL_DAYS).unwrap();
        assert_eq!(validated.seed.unwrap().chars().count(), MAX_SEED_LEN);

        let mut req = base_request();
        req.seed = Some("ç".repeat(MAX_SEED_LEN + 1));
        assert!(validate_generate_request(&req, DEFAULT_TTL_DAYS).is_err());
    }

    #[test]
    fn parse_set_and_background_cover_every_variant() {
        for (value, expected) in [
            ("set4", RoboSet::Set4),
            ("4", RoboSet::Set4),
            ("set5", RoboSet::Set5),
            ("5", RoboSet::Set5),
        ] {
            assert_eq!(RoboSet::parse(value).unwrap(), expected);
        }
        for (value, expected) in [
            ("bg1", Background::Bg1),
            ("bg2", Background::Bg2),
            ("", Background::None),
        ] {
            assert_eq!(Background::parse(value).unwrap(), expected);
        }
    }

    #[test]
    fn parse_set_accepts_numeric_and_prefixed_forms() {
        assert_eq!(RoboSet::parse("1").unwrap(), RoboSet::Set1);
        assert_eq!(RoboSet::parse("set3").unwrap(), RoboSet::Set3);
    }

    #[test]
    fn derive_seed_is_deterministic_and_index_sensitive() {
        let a = derive_seed("hello", 0);
        let b = derive_seed("hello", 0);
        let c = derive_seed("hello", 1);
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_eq!(a.len(), 64);
    }

    #[test]
    fn avatar_view_shortens_seed() {
        let record = AvatarRecord {
            id: "abc".into(),
            seed: "0123456789abcdefghij".into(),
            options: AvatarOptions {
                set: RoboSet::Set1,
                background: Background::None,
                size: 50,
            },
            created_at: Utc::now(),
            expires_at: Utc::now(),
            session_id: "s".into(),
            bytes: 0,
        };
        assert_eq!(record.view().seed_short, "0123456789abcdef");
    }

    #[test]
    fn parse_errors_keep_the_http_messages() {
        assert_eq!(
            RoboSet::parse("nope").unwrap_err().to_string(),
            "invalid set 'nope', expected set1..set5"
        );
        assert_eq!(
            Background::parse("nope").unwrap_err().to_string(),
            "invalid background 'nope', expected bg1, bg2 or none"
        );
    }

    #[test]
    fn validation_errors_keep_the_http_messages() {
        let mut req = base_request();
        req.count = 0;
        assert_eq!(
            validate_generate_request(&req, DEFAULT_TTL_DAYS)
                .unwrap_err()
                .to_string(),
            "count must be between 1 and 50"
        );

        let mut req = base_request();
        req.set = "set9".into();
        assert_eq!(
            validate_generate_request(&req, DEFAULT_TTL_DAYS)
                .unwrap_err()
                .to_string(),
            "invalid set 'set9', expected set1..set5"
        );

        let mut req = base_request();
        req.size = 7;
        assert_eq!(
            validate_generate_request(&req, DEFAULT_TTL_DAYS)
                .unwrap_err()
                .to_string(),
            format!("invalid size 7, allowed: {VALID_SIZES:?}")
        );

        let mut req = base_request();
        req.seed = Some("ç".repeat(MAX_SEED_LEN + 1));
        assert_eq!(
            validate_generate_request(&req, DEFAULT_TTL_DAYS)
                .unwrap_err()
                .to_string(),
            format!("seed must be at most {MAX_SEED_LEN} characters")
        );

        let mut req = base_request();
        req.ttl_days = Some(0);
        assert_eq!(
            validate_generate_request(&req, DEFAULT_TTL_DAYS)
                .unwrap_err()
                .to_string(),
            format!("ttl_days must be between 1 and {MAX_TTL_DAYS}")
        );
    }
}
