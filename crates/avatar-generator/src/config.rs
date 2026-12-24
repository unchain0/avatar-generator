use std::path::PathBuf;

/// Default PostgreSQL connection used by local development and `compose.yaml`.
pub const DEFAULT_DATABASE_URL: &str = "postgres://avatar:avatar@localhost:5432/avatar_generator";

#[derive(Debug, Clone)]
pub struct Config {
    pub port: u16,
    pub database_url: String,
    pub static_dir: PathBuf,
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
        let port = env_parse("PORT", 8080);
        let default_ttl_days = env_parse("TTL_DAYS", crate::models::DEFAULT_TTL_DAYS)
            .clamp(1, crate::models::MAX_TTL_DAYS);

        Self {
            port,
            database_url: env_string("DATABASE_URL", DEFAULT_DATABASE_URL),
            static_dir: env_path("STATIC_DIR", "./static"),
            robohash_base: env_string("ROBOHASH_BASE_URL", "https://robohash.org"),
            default_ttl_days,
            cleanup_interval_secs: 600,
            max_upstream_concurrency: 10,
            // A full batch (MAX_COUNT = 50) must fit in a fresh budget.
            rate_limit_per_minute: 60,
            preview_limit_per_minute: 240,
            max_total_avatars: env_parse("MAX_TOTAL_AVATARS", crate::models::MAX_TOTAL_AVATARS),
            max_total_bytes: env_parse("MAX_TOTAL_BYTES", crate::models::MAX_TOTAL_BYTES),
            archive_limit_per_minute: env_parse("ARCHIVE_LIMIT_PER_MINUTE", 10),
            archive_concurrency: 1,
            trusted_proxies: crate::proxy::from_env(),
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

fn env_path(key: &str, default: &str) -> PathBuf {
    PathBuf::from(env_string(key, default))
}

fn env_string(key: &str, default: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.to_string())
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

fn env_parse<T>(key: &str, default: T) -> T
where
    T: std::str::FromStr,
{
    std::env::var(key)
        .ok()
        .and_then(|v| v.parse::<T>().ok())
        .unwrap_or(default)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;
    use std::sync::Mutex;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn default_config_has_expected_values() {
        let config = Config::default();
        assert_eq!(config.port, 8080);
        assert_eq!(config.database_url, DEFAULT_DATABASE_URL);
        assert_eq!(config.static_dir, PathBuf::from("./static"));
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

    // Test the parsing logic directly without relying on global env vars
    #[test]
    fn env_parse_returns_default_when_unset() {
        // Use a unique key that won't conflict with other tests
        let key = "TEST_ENV_PARSE_UNSET_12345";
        env::remove_var(key);
        let result: u16 = env_parse(key, 42);
        assert_eq!(result, 42);
    }

    #[test]
    fn env_parse_parses_valid_value() {
        // Use a unique key and set/remove it atomically within the test
        let key = "TEST_ENV_PARSE_VALID_12345";
        env::set_var(key, "123");
        let result: u16 = env_parse(key, 0);
        assert_eq!(result, 123);
        env::remove_var(key);
    }

    #[test]
    fn env_parse_returns_default_on_invalid_value() {
        let key = "TEST_ENV_PARSE_INVALID_12345";
        env::set_var(key, "not-a-number");
        let result: u16 = env_parse(key, 99);
        assert_eq!(result, 99);
        env::remove_var(key);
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
    fn env_string_returns_default_and_custom_values() {
        let key = "{{SECRET_9qstg6xz}}";
        env::remove_var(key);
        assert_eq!(env_string(key, "fallback"), "fallback");
        env::set_var(key, "custom");
        assert_eq!(env_string(key, "fallback"), "custom");
        env::remove_var(key);
    }

    #[test]
    fn env_path_returns_default_when_unset() {
        let key = "TEST_ENV_PATH_UNSET_12345";
        env::remove_var(key);
        let result = env_path(key, "/default/path");
        assert_eq!(result, PathBuf::from("/default/path"));
    }

    #[test]
    fn from_env_reads_every_override_and_clamps_the_ttl() {
        let _guard = ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let keys = [
            "PORT",
            "TTL_DAYS",
            "STATIC_DIR",
            "ROBOHASH_BASE_URL",
            "TRUSTED_PROXY_CIDRS",
            "MAX_TOTAL_AVATARS",
            "MAX_TOTAL_BYTES",
            "ARCHIVE_LIMIT_PER_MINUTE",
        ];
        env::set_var("PORT", "1");
        let previous: Vec<(&str, Option<String>)> =
            keys.iter().map(|key| (*key, env::var(key).ok())).collect();

        env::set_var("PORT", "9091");
        env::set_var("TTL_DAYS", "999");
        env::set_var("STATIC_DIR", "/tmp/avatar-static");
        env::set_var("ROBOHASH_BASE_URL", "http://127.0.0.1:9");
        env::set_var("TRUSTED_PROXY_CIDRS", "203.0.113.0/24, 127.0.0.1/32");
        env::set_var("MAX_TOTAL_AVATARS", "12");
        env::set_var("MAX_TOTAL_BYTES", "4096");
        env::set_var("ARCHIVE_LIMIT_PER_MINUTE", "3");

        let config = Config::from_env();

        for (key, value) in previous {
            match value {
                Some(value) => env::set_var(key, value),
                None => env::remove_var(key),
            }
        }

        assert_eq!(config.port, 9091);
        assert_eq!(config.default_ttl_days, crate::models::MAX_TTL_DAYS);
        assert_eq!(config.static_dir, PathBuf::from("/tmp/avatar-static"));
        assert_eq!(config.robohash_base, "http://127.0.0.1:9");
        assert_eq!(config.trusted_proxies.len(), 2);
        assert!(config.trusted_proxies[0].contains("203.0.113.9".parse().unwrap()));
        assert_eq!(config.max_total_avatars, 12);
        assert_eq!(config.max_total_bytes, 4096);
        assert_eq!(config.archive_limit_per_minute, 3);
    }

    #[test]
    fn from_env_falls_back_to_defaults_when_unset() {
        let _guard = ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let keys = [
            "PORT",
            "TTL_DAYS",
            "STATIC_DIR",
            "ROBOHASH_BASE_URL",
            "TRUSTED_PROXY_CIDRS",
            "MAX_TOTAL_AVATARS",
            "MAX_TOTAL_BYTES",
            "ARCHIVE_LIMIT_PER_MINUTE",
        ];
        env::set_var("PORT", "7");
        let previous: Vec<(&str, Option<String>)> =
            keys.iter().map(|key| (*key, env::var(key).ok())).collect();
        for key in keys {
            env::remove_var(key);
        }

        let config = Config::from_env();

        for (key, value) in previous {
            if let Some(value) = value {
                env::set_var(key, value);
            }
        }

        assert_eq!(config.port, 8080);
        assert_eq!(
            config.database_url,
            env::var("DATABASE_URL").unwrap_or_else(|_| DEFAULT_DATABASE_URL.to_string())
        );
        assert_eq!(config.robohash_base, "https://robohash.org");
        assert_eq!(config.default_ttl_days, crate::models::DEFAULT_TTL_DAYS);
        assert_eq!(config.trusted_proxies, [] as [crate::proxy::Cidr; 0]);
        assert_eq!(config.max_total_avatars, crate::models::MAX_TOTAL_AVATARS);
        assert_eq!(config.max_total_bytes, crate::models::MAX_TOTAL_BYTES);
        assert_eq!(config.archive_limit_per_minute, 10);
    }

    #[test]
    fn env_path_returns_custom_when_set() {
        let key = "TEST_ENV_PATH_CUSTOM_12345";
        env::set_var(key, "/custom/path");
        let result = env_path(key, "/default/path");
        assert_eq!(result, PathBuf::from("/custom/path"));
        env::remove_var(key);
    }
}
