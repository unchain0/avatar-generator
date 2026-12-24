//! The per-invocation subrequest budget.
//!
//! Workers Free allows 50 subrequests per invocation and Workers Paid allows
//! 10,000. The number is a binding (`MAX_SUBREQUESTS`) instead of a constant,
//! and a batch that does not fit is refused before the first fetch with a typed
//! 503, never a runtime 500.

use crate::contract::AppError;

/// Upstream fetches plus R2 writes for one batch.
///
/// The session listing that reads the view of the session is not charged
/// here, matching the accepted accounting in `ACCEPTANCE.md`: a batch of 50
/// costs 50 fetches + 50 R2 puts = 100.
#[must_use]
pub const fn batch_cost(count: u32) -> u32 {
    count.saturating_mul(2)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubrequestBudget {
    limit: u32,
    used: u32,
}

impl SubrequestBudget {
    #[must_use]
    pub const fn new(limit: u32) -> Self {
        Self { limit, used: 0 }
    }

    #[must_use]
    pub const fn limit(&self) -> u32 {
        self.limit
    }

    #[must_use]
    pub const fn used(&self) -> u32 {
        self.used
    }

    #[must_use]
    pub const fn remaining(&self) -> u32 {
        self.limit.saturating_sub(self.used)
    }

    /// Charges `cost` subrequests.
    ///
    /// # Errors
    ///
    /// Returns [`AppError::BudgetExceeded`] with the needed cost and the
    /// invocation limit when the charge does not fit.
    pub const fn charge(&mut self, cost: u32) -> Result<(), AppError> {
        match self.used.checked_add(cost) {
            Some(total) if total <= self.limit => {
                self.used = total;
                Ok(())
            }
            _ => Err(AppError::BudgetExceeded {
                needed: cost,
                limit: self.limit,
            }),
        }
    }

    /// Refuses a batch before any work happens when its full cost cannot fit
    /// in the invocation.
    ///
    /// # Errors
    ///
    /// Returns [`AppError::BudgetExceeded`] when the batch cost exceeds the
    /// remaining budget.
    pub const fn admit_batch(&mut self, count: u32) -> Result<(), AppError> {
        let needed = batch_cost(count);
        if needed > self.remaining() {
            return Err(AppError::BudgetExceeded {
                needed,
                limit: self.limit,
            });
        }
        self.charge(needed)
    }
}

/// Parses `MAX_SUBREQUESTS`. An unset or unusable value falls back to the
/// paid default instead of failing the invocation: the binding is an operator
/// knob, not a request input.
#[must_use]
pub fn parse_limit(value: Option<&str>) -> u32 {
    value
        .and_then(|raw| raw.trim().parse::<u32>().ok())
        .filter(|parsed| *parsed > 0)
        .unwrap_or(crate::contract::DEFAULT_MAX_SUBREQUESTS)
}

/// Upstream concurrency is capped by the runtime's six-connection limit; the
/// binding may lower it, never raise it.
#[must_use]
pub fn parse_concurrency(value: Option<&str>) -> usize {
    value
        .and_then(|raw| raw.trim().parse::<usize>().ok())
        .filter(|parsed| *parsed > 0)
        .map_or(crate::contract::MAX_UPSTREAM_CONCURRENCY, |parsed| {
            parsed.min(crate::contract::MAX_UPSTREAM_CONCURRENCY)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::{DEFAULT_MAX_SUBREQUESTS, FREE_MAX_SUBREQUESTS};

    #[test]
    fn batch_cost_counts_fetch_and_put() {
        assert_eq!(batch_cost(1), 2);
        assert_eq!(batch_cost(50), 100);
        assert_eq!(batch_cost(0), 0);
    }

    #[test]
    fn a_batch_of_fifty_does_not_fit_the_free_budget() {
        let mut budget = SubrequestBudget::new(FREE_MAX_SUBREQUESTS);
        let error = budget.admit_batch(50).unwrap_err();
        assert_eq!(
            error,
            AppError::BudgetExceeded {
                needed: 100,
                limit: 50
            }
        );
        assert_eq!(error.status(), 503);
        assert!(error.to_string().contains("needs 100 subrequests"));
        assert_eq!(budget.used(), 0);
    }

    #[test]
    fn a_batch_of_fifty_fits_the_paid_budget() {
        let mut budget = SubrequestBudget::new(DEFAULT_MAX_SUBREQUESTS);
        budget.admit_batch(50).unwrap();
        budget.admit_batch(50).unwrap();
        assert_eq!(budget.used(), 200);
        assert_eq!(budget.remaining(), 9_800);
    }

    #[test]
    fn charge_refuses_to_go_over_the_limit() {
        let mut budget = SubrequestBudget::new(3);
        budget.charge(2).unwrap();
        let error = budget.charge(2).unwrap_err();
        assert_eq!(
            error,
            AppError::BudgetExceeded {
                needed: 2,
                limit: 3
            }
        );
        assert_eq!(budget.used(), 2);
    }

    /// The committed deployment file is what the published Worker reads; the
    /// code default only applies when the binding is absent. A file that
    /// promises a paid budget on a Free account turns the typed 503 into a
    /// platform failure in the middle of a batch, so the file is asserted here.
    const WRANGLER_TOML: &str = include_str!("../wrangler.toml");

    fn committed_binding(name: &str) -> Option<String> {
        WRANGLER_TOML.lines().find_map(|line| {
            let (key, value) = line.split_once('=')?;
            if key.trim() != name {
                return None;
            }
            Some(value.trim().trim_matches('"').to_string())
        })
    }

    #[test]
    fn the_committed_binding_matches_the_free_plan() {
        assert_eq!(FREE_MAX_SUBREQUESTS, 50);
        let committed = committed_binding("MAX_SUBREQUESTS").expect(
            "wrangler.toml must set MAX_SUBREQUESTS explicitly; the code default is the paid budget",
        );
        assert_eq!(parse_limit(Some(&committed)), FREE_MAX_SUBREQUESTS);

        let mut budget = SubrequestBudget::new(parse_limit(Some(&committed)));
        budget
            .admit_batch(25)
            .expect("a batch of 25 costs 50 subrequests");
        assert_eq!(budget.used(), 50);

        let error = SubrequestBudget::new(parse_limit(Some(&committed)))
            .admit_batch(26)
            .expect_err("a batch of 26 costs 52 subrequests");
        assert_eq!(
            error,
            AppError::BudgetExceeded {
                needed: 52,
                limit: 50
            }
        );
        assert_eq!(error.status(), 503);

        let error = SubrequestBudget::new(parse_limit(Some(&committed)))
            .admit_batch(50)
            .expect_err("a batch of 50 costs 100 subrequests");
        assert_eq!(error.status(), 503);
        assert_eq!(
            error.to_string(),
            "batch needs 100 subrequests but the invocation budget is 50"
        );
    }

    /// The renderer URL is an encrypted secret, not a `[vars]` entry. A
    /// variable and a secret sharing a name fail the deploy with Cloudflare
    /// 10053 "Binding name already in use", so the file must never bind it.
    #[test]
    fn the_renderer_url_is_a_secret_not_a_committed_variable() {
        assert!(
            committed_binding("ROBOHASH_BASE_URL").is_none(),
            "wrangler.toml must not bind ROBOHASH_BASE_URL; set it with `wrangler secret put ROBOHASH_BASE_URL`"
        );
    }

    /// State lives in R2 only: the PNG plus its session record in the object
    /// metadata. A KV binding brings back the per-key write quota that answered
    /// `503` once 1,000 puts were spent in a day, so the committed file must not
    /// declare one again.
    #[test]
    fn the_state_store_is_r2_without_a_kv_binding() {
        assert!(
            !WRANGLER_TOML.contains("kv_namespaces"),
            "wrangler.toml must not declare kv_namespaces: state lives in R2 (KV Free allows 1,000 puts a day)"
        );
        assert!(
            !WRANGLER_TOML.contains("\"SESSIONS\""),
            "wrangler.toml must not bind SESSIONS: the session record lives in the R2 object metadata"
        );
    }

    #[test]
    fn the_limit_and_concurrency_bindings_are_safe() {
        assert_eq!(parse_limit(None), DEFAULT_MAX_SUBREQUESTS);
        assert_eq!(parse_limit(Some("50")), 50);
        assert_eq!(parse_limit(Some("nope")), DEFAULT_MAX_SUBREQUESTS);
        assert_eq!(parse_limit(Some("0")), DEFAULT_MAX_SUBREQUESTS);

        assert_eq!(parse_concurrency(None), 6);
        assert_eq!(parse_concurrency(Some("2")), 2);
        assert_eq!(parse_concurrency(Some("99")), 6);
        assert_eq!(parse_concurrency(Some("nope")), 6);
    }
}
