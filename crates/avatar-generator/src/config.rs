use std::path::PathBuf;

/// Default PostgreSQL connection used by local development and `compose.yaml`.
pub const DEFAULT_DATABASE_URL: &str = "postgres://avatar:avatar@localhost:5432/avatar_generator";

#[derive(Debug, Clone)]
pub struct Config {
    pub port: u16,
    pub database_url: String,
    pub static_dir: PathBuf,
    pub leptos_site_root: PathBuf,
    pub robohash_base: String,
    pub default_ttl_days: i64,
    pub cleanup_interval_secs: u64,
    pub max_upstream_concurrency: usize,
    pub rate_limit_per_minute: u32,
    pub preview_limit_per_minute: u32,
    pub max_total_avatars: usize,
    pub max_total_bytes: u64,
    pub archive_limit_per_minute: u32,
    pub archive_concurrency: usize,
    pub trusted_proxies: Vec<crate::proxy::Cidr>,
}

impl Config {
    #[must_use]
    pub fn from_env() -> Self {
        Self::from_lookup(&|key| std::env::var(key).ok())
    }

    fn from_lookup(lookup: &impl Fn(&str) -> Option<String>) -> Self {
        let port = lookup_parse(lookup, "PORT", 8080);
        let default_ttl_days = lookup_parse(lookup, "TTL_DAYS", crate::models::DEFAULT_TTL_DAYS)
            .clamp(1, crate::models::MAX_TTL_DAYS);

        Self {
            port,
            database_url: lookup_string(lookup, "DATABASE_URL", DEFAULT_DATABASE_URL),
            static_dir: lookup_path(lookup, "STATIC_DIR", "./static"),
            leptos_site_root: lookup_path(lookup, "LEPTOS_SITE_ROOT", "target/site"),
            robohash_base: lookup_string(lookup, "ROBOHASH_BASE_URL", "https://robohash.org"),
            default_ttl_days,
            cleanup_interval_secs: 600,
            max_upstream_concurrency: 10,
            // A full batch (MAX_COUNT = 50) must fit in a fresh budget.
            rate_limit_per_minute: 60,
            preview_limit_per_minute: 240,
            max_total_avatars: lookup_parse(
                lookup,
                "MAX_TOTAL_AVATARS",
                crate::models::MAX_TOTAL_AVATARS,
            ),
            max_total_bytes: lookup_parse(
                lookup,
                "MAX_TOTAL_BYTES",
                crate::models::MAX_TOTAL_BYTES,
            ),
            archive_limit_per_minute: lookup_parse(lookup, "ARCHIVE_LIMIT_PER_MINUTE", 10),
            archive_concurrency: 1,
            trusted_proxies: lookup("TRUSTED_PROXY_CIDRS").map_or_else(Vec::new, |value| {
                crate::proxy::parse_list(&value)
                    .unwrap_or_else(|error| env_error("TRUSTED_PROXY_CIDRS", error))
            }),
        }
    }

    /// The store enforces the global ceilings; this is the single mapping from
    /// the environment to its own vocabulary.
    #[must_use]
    pub const fn store_limits(&self) -> crate::store::Limits {
        crate::store::Limits {
            avatars: self.max_total_avatars,
            bytes: self.max_total_bytes,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            port: 8080,
            database_url: DEFAULT_DATABASE_URL.to_string(),
            static_dir: PathBuf::from("./static"),
            leptos_site_root: PathBuf::from("target/site"),
            robohash_base: "https://robohash.org".to_string(),
            default_ttl_days: crate::models::DEFAULT_TTL_DAYS,
            cleanup_interval_secs: 600,
            max_upstream_concurrency: 10,
            rate_limit_per_minute: 60,
            preview_limit_per_minute: 240,
            max_total_avatars: crate::models::MAX_TOTAL_AVATARS,
            max_total_bytes: crate::models::MAX_TOTAL_BYTES,
            archive_limit_per_minute: 10,
            archive_concurrency: 1,
            trusted_proxies: Vec::new(),
        }
    }
}

fn lookup_path(lookup: &impl Fn(&str) -> Option<String>, key: &str, default: &str) -> PathBuf {
    PathBuf::from(lookup_string(lookup, key, default))
}

fn lookup_string(lookup: &impl Fn(&str) -> Option<String>, key: &str, default: &str) -> String {
    lookup(key).unwrap_or_else(|| default.to_string())
}

/// Boot failure that names the fix, not the symptom.
///
/// # Panics
///
/// Always panics. A malformed `TRUSTED_PROXY_CIDRS` stops the process instead
/// of running with an unintended trust set.
pub fn env_error(name: &str, error: impl std::fmt::Display) -> ! {
    panic!(
        "{name}: {error}; set it to a comma-separated list of IPs or CIDRs, \
         or unset it so no forwarded header is trusted"
    )
}

fn lookup_parse<T>(lookup: &impl Fn(&str) -> Option<String>, key: &str, default: T) -> T
where
    T: std::str::FromStr,
{
    lookup(key)
        .and_then(|v| v.parse::<T>().ok())
        .unwrap_or(default)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn lookup(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
            .collect();
        move |key| map.get(key).cloned()
    }

    #[test]
    fn default_config_has_expected_values() {
        let config = Config::default();
        assert_eq!(config.port, 8080);
        assert_eq!(config.database_url, DEFAULT_DATABASE_URL);
        assert_eq!(config.static_dir, PathBuf::from("./static"));
        assert_eq!(config.leptos_site_root, PathBuf::from("target/site"));
        assert_eq!(config.robohash_base, "https://robohash.org");
        assert_eq!(config.default_ttl_days, crate::models::DEFAULT_TTL_DAYS);
        assert_eq!(config.cleanup_interval_secs, 600);
        assert_eq!(config.max_upstream_concurrency, 10);
        assert_eq!(config.rate_limit_per_minute, 60);
        assert!(
            config.rate_limit_per_minute >= crate::models::MAX_COUNT,
            "a fresh budget must admit one full batch"
        );
        assert_eq!(config.preview_limit_per_minute, 240);
        assert_eq!(config.max_total_avatars, crate::models::MAX_TOTAL_AVATARS);
        assert_eq!(config.max_total_bytes, crate::models::MAX_TOTAL_BYTES);
        assert_eq!(config.archive_limit_per_minute, 10);
        assert_eq!(config.archive_concurrency, 1);
        assert_eq!(config.trusted_proxies, [] as [crate::proxy::Cidr; 0]);
    }

    #[test]
    fn lookup_parse_returns_default_when_unset() {
        let result: u16 = lookup_parse(&lookup(&[]), "UNSET", 42);
        assert_eq!(result, 42);
    }

    #[test]
    fn lookup_parse_parses_valid_value() {
        let result: u16 = lookup_parse(&lookup(&[("VALUE", "123")]), "VALUE", 0);
        assert_eq!(result, 123);
    }

    #[test]
    fn lookup_parse_returns_default_on_invalid_value() {
        let result: u16 = lookup_parse(&lookup(&[("VALUE", "not-a-number")]), "VALUE", 99);
        assert_eq!(result, 99);
    }

    #[test]
    #[should_panic(expected = "TRUSTED_PROXY_CIDRS: invalid trusted proxy `nope`")]
    fn env_error_names_the_variable_and_the_fix() {
        env_error(
            "TRUSTED_PROXY_CIDRS",
            crate::proxy::CidrError::Invalid {
                value: "nope".to_string(),
            },
        );
    }

    #[test]
    fn lookup_string_returns_default_and_custom_values() {
        assert_eq!(lookup_string(&lookup(&[]), "VALUE", "fallback"), "fallback");
        assert_eq!(
            lookup_string(&lookup(&[("VALUE", "custom")]), "VALUE", "fallback"),
            "custom"
        );
    }

    #[test]
    fn lookup_path_returns_default_when_unset() {
        let result = lookup_path(&lookup(&[]), "VALUE", "/default/path");
        assert_eq!(result, PathBuf::from("/default/path"));
    }

    #[test]
    fn lookup_path_returns_custom_when_set() {
        let result = lookup_path(
            &lookup(&[("VALUE", "/custom/path")]),
            "VALUE",
            "/default/path",
        );
        assert_eq!(result, PathBuf::from("/custom/path"));
    }

    #[test]
    fn from_lookup_reads_every_override_and_clamps_the_ttl() {
        let config = Config::from_lookup(&lookup(&[
            ("PORT", "9091"),
            ("TTL_DAYS", "999"),
            ("STATIC_DIR", "/tmp/avatar-static"),
            ("LEPTOS_SITE_ROOT", "/tmp/leptos-site"),
            ("ROBOHASH_BASE_URL", "http://127.0.0.1:9"),
            ("TRUSTED_PROXY_CIDRS", "203.0.113.0/24, 127.0.0.1/32"),
            ("MAX_TOTAL_AVATARS", "12"),
            ("MAX_TOTAL_BYTES", "4096"),
            ("ARCHIVE_LIMIT_PER_MINUTE", "3"),
        ]));

        assert_eq!(config.port, 9091);
        assert_eq!(config.default_ttl_days, crate::models::MAX_TTL_DAYS);
        assert_eq!(config.static_dir, PathBuf::from("/tmp/avatar-static"));
        assert_eq!(config.leptos_site_root, PathBuf::from("/tmp/leptos-site"));
        assert_eq!(config.robohash_base, "http://127.0.0.1:9");
        assert_eq!(config.trusted_proxies.len(), 2);
        assert!(config.trusted_proxies[0].contains("203.0.113.9".parse().unwrap()));
        assert_eq!(config.max_total_avatars, 12);
        assert_eq!(config.max_total_bytes, 4096);
        assert_eq!(config.archive_limit_per_minute, 3);
    }

    #[test]
    fn from_lookup_falls_back_to_defaults_when_unset() {
        let config = Config::from_lookup(&lookup(&[]));

        assert_eq!(config.port, 8080);
        assert_eq!(config.database_url, DEFAULT_DATABASE_URL);
        assert_eq!(config.static_dir, PathBuf::from("./static"));
        assert_eq!(config.leptos_site_root, PathBuf::from("target/site"));
        assert_eq!(config.robohash_base, "https://robohash.org");
        assert_eq!(config.default_ttl_days, crate::models::DEFAULT_TTL_DAYS);
        assert_eq!(config.trusted_proxies, [] as [crate::proxy::Cidr; 0]);
        assert_eq!(config.max_total_avatars, crate::models::MAX_TOTAL_AVATARS);
        assert_eq!(config.max_total_bytes, crate::models::MAX_TOTAL_BYTES);
        assert_eq!(config.archive_limit_per_minute, 10);
    }

    #[test]
    #[should_panic(expected = "TRUSTED_PROXY_CIDRS: invalid trusted proxy `nope`")]
    fn from_lookup_rejects_a_malformed_proxy_list() {
        let _ = Config::from_lookup(&lookup(&[("TRUSTED_PROXY_CIDRS", "nope")]));
    }

    #[test]
    fn from_env_reads_process_defaults() {
        let config = Config::from_env();
        assert_eq!(config.cleanup_interval_secs, 600);
        assert_eq!(config.max_upstream_concurrency, 10);
        assert_eq!(config.rate_limit_per_minute, 60);
        assert_eq!(config.preview_limit_per_minute, 240);
        assert_eq!(config.archive_concurrency, 1);
    }
}
