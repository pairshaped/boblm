//! Per-account Claude routing. Unknown and expired samples do not invent meter readings.
use crate::CLAUDE_ACCOUNT_CUTOFF_PERCENT;

#[derive(Clone, Debug)]
pub struct PlanAccount {
    pub key: &'static str,
    pub used_percent: Option<f64>,
    pub resets_at: Option<i64>,
    pub exhausted_until: Option<i64>,
}

/// Whether a weekly reading means the allowance has run out: 100% used, in a window that has
/// not reset. The single definition behind `PlanAccount::run_out` and the runner's reading of
/// an unnamed usage-limit failure.
pub fn weekly_reading_exhausted(used_percent: f64, resets_at: Option<i64>, now: i64) -> bool {
    used_percent.is_finite()
        && used_percent >= 100.0
        && !resets_at.is_some_and(|reset| reset <= now)
}

impl PlanAccount {
    /// Whether new chats may be routed here: more than the cutoff left. Running chats do not use
    /// this; see `run_out`.
    pub fn available(&self, now: i64) -> bool {
        !self.exhausted_until.is_some_and(|until| until > now)
            && (self.resets_at.is_some_and(|reset| reset <= now)
                || self.used_percent.is_none_or(|used| {
                    used.is_finite() && used < 100.0 - CLAUDE_ACCOUNT_CUTOFF_PERCENT
                }))
    }

    /// True once the account has actually run out: a usage-limit mark that has not expired, or
    /// a weekly reading of 100% whose window has not reset. The routing cutoff plays no part,
    /// so a running chat uses the last of the allowance before it switches (ADR 0047).
    pub fn run_out(&self, now: i64) -> bool {
        self.exhausted_until.is_some_and(|until| until > now)
            || self
                .used_percent
                .is_some_and(|used| weekly_reading_exhausted(used, self.resets_at, now))
    }
}

/// Where a running chat on `source` moves, if anywhere: nowhere while `source` has not run
/// out, else the account that has not run out and is not in `excluded` whose weekly reset
/// comes first. A destination inside the routing cutoff still counts, because the chat would
/// otherwise sit on an account that cannot run a turn. Every switch decision goes through here.
pub fn switch_target<'a>(
    accounts: &'a [PlanAccount],
    source: &str,
    excluded: &[&str],
    now: i64,
) -> Option<&'a PlanAccount> {
    if !accounts
        .iter()
        .any(|account| account.key == source && account.run_out(now))
    {
        return None;
    }
    accounts
        .iter()
        .filter(|account| {
            account.key != source && !excluded.contains(&account.key) && !account.run_out(now)
        })
        .min_by_key(|account| account.resets_at.unwrap_or(i64::MAX))
}

/// Drain the account whose weekly reset is first. Stable ties keep configuration order.
pub fn choose(accounts: &[PlanAccount], now: i64) -> Option<&PlanAccount> {
    choose_where(accounts, now, |_| true)
}

/// `choose` among accounts whose weekly use is below `max_percent` (or unknown, or past its
/// reset). The Haiku plan reviewer step uses this with its own, lower ceiling.
pub fn choose_below(accounts: &[PlanAccount], now: i64, max_percent: f64) -> Option<&PlanAccount> {
    choose_where(accounts, now, |account| {
        account.resets_at.is_some_and(|reset| reset <= now)
            || account.used_percent.is_none_or(|used| used < max_percent)
    })
}

fn choose_where(
    accounts: &[PlanAccount],
    now: i64,
    allowed: impl Fn(&PlanAccount) -> bool,
) -> Option<&PlanAccount> {
    accounts
        .iter()
        .filter(|account| account.available(now) && allowed(account))
        .min_by_key(|account| account.resets_at.unwrap_or(i64::MAX))
}

/// Owner requests always get an enabled account, even when every plan is at its
/// cutoff. A single enabled account keeps the existing explicit-chat behavior.
pub fn choose_for_owner(accounts: &[PlanAccount], now: i64) -> Option<&PlanAccount> {
    choose(accounts, now).or_else(|| {
        accounts
            .iter()
            .min_by_key(|account| account.resets_at.unwrap_or(i64::MAX))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn choose_below_skips_accounts_at_the_ceiling_and_keeps_earliest_reset() {
        let account = |key, used, reset| PlanAccount {
            key,
            used_percent: Some(used),
            resets_at: Some(reset),
            exhausted_until: None,
        };
        let accounts = [account("a", 85.0, 2000), account("b", 50.0, 3000)];
        assert_eq!(choose(&accounts, 1000).unwrap().key, "a");
        assert_eq!(choose_below(&accounts, 1000, 80.0).unwrap().key, "b");
        let both = [account("a", 85.0, 2000), account("b", 80.0, 3000)];
        assert!(choose_below(&both, 1000, 80.0).is_none());
        let low = [account("a", 10.0, 3000), account("b", 20.0, 2000)];
        assert_eq!(choose_below(&low, 1000, 80.0).unwrap().key, "b");
    }

    #[test]
    fn claude_account_choice_drains_first_then_cutoff_and_reset() {
        let mut accounts = vec![
            PlanAccount {
                key: "a",
                used_percent: Some(97.9),
                resets_at: Some(200),
                exhausted_until: None,
            },
            PlanAccount {
                key: "b",
                used_percent: Some(1.0),
                resets_at: Some(300),
                exhausted_until: None,
            },
        ];
        assert_eq!(choose(&accounts, 100).unwrap().key, "a");
        accounts[0].used_percent = Some(98.0);
        assert_eq!(choose(&accounts, 100).unwrap().key, "b");
        assert_eq!(choose(&accounts, 200).unwrap().key, "a");
        accounts[0].exhausted_until = Some(250);
        assert_eq!(choose(&accounts, 200).unwrap().key, "b");
        accounts[1].used_percent = Some(100.0);
        assert!(choose(&accounts, 200).is_none());
        accounts[0].used_percent = None;
        assert_eq!(choose(&accounts[..1], 250).unwrap().key, "a");
    }
    #[test]
    fn a_running_chat_switches_only_when_the_account_has_run_out() {
        let account = |used: Option<f64>, reset: Option<i64>, mark: Option<i64>| PlanAccount {
            key: "a",
            used_percent: used,
            resets_at: reset,
            exhausted_until: mark,
        };
        // The routing cutoff leaves new chats off at 98%, but a running chat is not out yet.
        for used in [98.0, 99.0, 99.99] {
            let at_cutoff = account(Some(used), Some(500), None);
            assert!(!at_cutoff.available(100));
            assert!(!at_cutoff.run_out(100), "{used}");
        }
        assert!(account(Some(100.0), Some(500), None).run_out(100));
        assert!(account(Some(100.0), None, None).run_out(100));
        // A reading whose window already reset, and an expired mark, no longer count.
        assert!(!account(Some(100.0), Some(100), None).run_out(100));
        assert!(account(None, None, Some(101)).run_out(100));
        assert!(!account(Some(10.0), Some(500), Some(100)).run_out(100));
        assert!(!account(None, None, None).run_out(100));
    }
    #[test]
    fn a_switch_may_land_on_an_account_inside_the_routing_cutoff() {
        let accounts = vec![
            PlanAccount {
                key: "a",
                used_percent: Some(100.0),
                resets_at: Some(200),
                exhausted_until: None,
            },
            PlanAccount {
                key: "b",
                used_percent: Some(99.0),
                resets_at: Some(300),
                exhausted_until: None,
            },
        ];
        assert!(choose(&accounts, 100).is_none());
        assert_eq!(switch_target(&accounts, "a", &[], 100).unwrap().key, "b");
        assert!(switch_target(&accounts[..1], "a", &[], 100).is_none());
        // A chat's own exclusions, and a source that has not run out, move nothing.
        assert!(switch_target(&accounts, "a", &["b"], 100).is_none());
        assert!(switch_target(&accounts, "b", &[], 100).is_none());
    }
    #[test]
    fn claude_owner_creation_keeps_the_single_account_and_falls_back_when_all_are_full() {
        let accounts = vec![
            PlanAccount {
                key: "a",
                used_percent: Some(100.0),
                resets_at: Some(300),
                exhausted_until: Some(300),
            },
            PlanAccount {
                key: "b",
                used_percent: Some(99.0),
                resets_at: Some(200),
                exhausted_until: Some(200),
            },
        ];
        assert_eq!(choose_for_owner(&accounts[..1], 100).unwrap().key, "a");
        assert_eq!(choose_for_owner(&accounts, 100).unwrap().key, "b");
        assert!(
            choose(&accounts, 100).is_none(),
            "Role spawns still enforce the cutoff"
        );
        assert!(choose_for_owner(&[], 100).is_none());
    }
}
