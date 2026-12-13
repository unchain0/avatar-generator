//! Retry policy for writes to the per-session KV key.
//!
//! Cloudflare KV allows roughly one write per second to the same key. A burst
//! of `/generate` calls from one browser hits that limit even when the global
//! rate limiter still allows the request, so the session index write retries
//! with a short, deterministic backoff before giving up.

use std::time::Duration;

/// Wait before each retry, in order. Three retries means four attempts.
/// The total (1050 ms) pushes the last attempt past KV's one-second window for
/// writes to the same key, so a collision on a sequential burst can recover.
pub const BACKOFF_MS: [u64; 3] = [50, 250, 750];

/// What to do after a failed attempt, given how many retries were already used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    Retry(Duration),
    GiveUp,
}

pub fn next_after_failure(retries_used: u32) -> Next {
    match BACKOFF_MS.get(retries_used as usize) {
        Some(ms) => Next::Retry(Duration::from_millis(*ms)),
        None => Next::GiveUp,
    }
}

/// Total attempts a caller makes before reporting exhaustion.
pub fn max_attempts() -> u32 {
    BACKOFF_MS.len() as u32 + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mirrors the async loop in `Site::save_session` without sleeping.
    fn simulate(outcomes: &[bool]) -> (Result<u32, u32>, Vec<u64>) {
        let mut retries = 0;
        let mut delays = Vec::new();
        loop {
            let ok = outcomes.get(retries as usize).copied().unwrap_or(false);
            if ok {
                return (Ok(retries), delays);
            }
            match next_after_failure(retries) {
                Next::Retry(delay) => {
                    delays.push(delay.as_millis() as u64);
                    retries += 1;
                }
                Next::GiveUp => return (Err(retries + 1), delays),
            }
        }
    }

    #[test]
    fn backoff_is_short_and_deterministic() {
        assert_eq!(max_attempts(), 4);
        assert_eq!(
            next_after_failure(0),
            Next::Retry(Duration::from_millis(50))
        );
        assert_eq!(
            next_after_failure(1),
            Next::Retry(Duration::from_millis(250))
        );
        assert_eq!(
            next_after_failure(2),
            Next::Retry(Duration::from_millis(750))
        );
        assert_eq!(next_after_failure(3), Next::GiveUp);
        assert_eq!(next_after_failure(99), Next::GiveUp);
    }

    #[test]
    fn succeeds_on_the_second_attempt_with_one_backoff() {
        let (result, delays) = simulate(&[false, true]);
        assert_eq!(result, Ok(1));
        assert_eq!(delays, vec![50]);
    }

    #[test]
    fn exhaustion_takes_four_attempts_then_gives_up() {
        let (result, delays) = simulate(&[false, false, false, false, true]);
        assert_eq!(result, Err(4));
        assert_eq!(delays, vec![50, 250, 750]);
    }
}
