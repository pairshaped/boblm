//! Pure role routing for BobLM subagents (ADR 0043). No I/O and no clock beyond the
//! caller's `now`, so every step boundary is table-testable.
use crate::*;

/// A role a parent can ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Implementer,
    Reviewer,
    Planner,
}

impl Role {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "implementer" => Some(Self::Implementer),
            "reviewer" => Some(Self::Reviewer),
            "planner" => Some(Self::Planner),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Implementer => "implementer",
            Self::Reviewer => "reviewer",
            Self::Planner => "planner",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Implementer => "implementer",
            Self::Reviewer => "reviewer",
            Self::Planner => "planner",
        }
    }
}

/// Implementer work is either simple or hard. Other roles take no difficulty.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Difficulty {
    Simple,
    Hard,
}

impl Difficulty {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "simple" => Some(Self::Simple),
            "hard" => Some(Self::Hard),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Simple => "simple",
            Self::Hard => "hard",
        }
    }
}

/// The provider account a routing step needs. B and C map these to concrete homes and keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountKind {
    CodexPlan,
    ClaudePlan,
    OpenAiApi,
    ClaudeApi,
    DeepSeek,
    Fireworks,
}

impl AccountKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CodexPlan => "codex-plan",
            Self::ClaudePlan => "claude-plan",
            Self::OpenAiApi => "openai-api",
            Self::ClaudeApi => "claude-api",
            Self::DeepSeek => "deepseek",
            Self::Fireworks => "fireworks",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::CodexPlan => "Codex plan",
            Self::ClaudePlan => "Claude plan",
            Self::OpenAiApi => "OpenAI API credit",
            Self::ClaudeApi => "Claude API credit",
            Self::DeepSeek => "DeepSeek",
            Self::Fireworks => "Fireworks",
        }
    }
}

/// One ordered routing step. The same step id appears in only one role chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepId {
    ImplementerCodexPlan,
    ImplementerClaude,
    /// Exists only to read old receipts and stored sessions. Routing never produces it.
    ImplementerCodexCredits,
    /// Exists only to read old receipts and stored sessions. Routing never produces it.
    ImplementerDeepSeek,
    ReviewerOpenAiApi,
    ReviewerCodexPlan,
    ReviewerClaudeApi,
    ReviewerClaudePlan,
    ReviewerDeepSeek,
    ReviewerFireworks,
    PlannerClaude,
    PlannerCodexPlan,
}

impl StepId {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "implementer-codex-plan" => Some(Self::ImplementerCodexPlan),
            "implementer-claude" => Some(Self::ImplementerClaude),
            "implementer-codex-credits" => Some(Self::ImplementerCodexCredits),
            "implementer-deepseek" => Some(Self::ImplementerDeepSeek),
            "reviewer-claude-api" => Some(Self::ReviewerClaudeApi),
            "reviewer-claude-plan" => Some(Self::ReviewerClaudePlan),
            "reviewer-openai-api" => Some(Self::ReviewerOpenAiApi),
            "reviewer-codex-plan" => Some(Self::ReviewerCodexPlan),
            "reviewer-deepseek" => Some(Self::ReviewerDeepSeek),
            "reviewer-fireworks" => Some(Self::ReviewerFireworks),
            "planner-claude" => Some(Self::PlannerClaude),
            "planner-codex-plan" => Some(Self::PlannerCodexPlan),
            _ => None,
        }
    }

    pub fn account(self) -> AccountKind {
        match self {
            Self::ImplementerCodexPlan
            | Self::ImplementerCodexCredits
            | Self::PlannerCodexPlan
            | Self::ReviewerCodexPlan => AccountKind::CodexPlan,
            Self::ReviewerClaudeApi => AccountKind::ClaudeApi,
            Self::ImplementerClaude | Self::PlannerClaude | Self::ReviewerClaudePlan => {
                AccountKind::ClaudePlan
            }
            Self::ImplementerDeepSeek | Self::ReviewerDeepSeek => AccountKind::DeepSeek,
            Self::ReviewerFireworks => AccountKind::Fireworks,
            Self::ReviewerOpenAiApi => AccountKind::OpenAiApi,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::ImplementerCodexPlan => "implementer-codex-plan",
            Self::ImplementerClaude => "implementer-claude",
            Self::ImplementerCodexCredits => "implementer-codex-credits",
            Self::ImplementerDeepSeek => "implementer-deepseek",
            Self::ReviewerClaudeApi => "reviewer-claude-api",
            Self::ReviewerClaudePlan => "reviewer-claude-plan",
            Self::ReviewerOpenAiApi => "reviewer-openai-api",
            Self::ReviewerCodexPlan => "reviewer-codex-plan",
            Self::ReviewerDeepSeek => "reviewer-deepseek",
            Self::ReviewerFireworks => "reviewer-fireworks",
            Self::PlannerClaude => "planner-claude",
            Self::PlannerCodexPlan => "planner-codex-plan",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ImplementerCodexPlan | Self::PlannerCodexPlan | Self::ReviewerCodexPlan => {
                "Codex plan allowance"
            }
            Self::ImplementerClaude | Self::ReviewerClaudePlan => "Claude plan allowance",
            Self::ImplementerCodexCredits => "Codex plan credits",
            Self::ImplementerDeepSeek => "DeepSeek fallback",
            Self::ReviewerClaudeApi => "Claude API credit",
            Self::ReviewerOpenAiApi => "OpenAI API credit",
            Self::ReviewerDeepSeek => "DeepSeek fallback",
            Self::ReviewerFireworks => "DeepSeek on Fireworks",
            Self::PlannerClaude => "Claude plan allowance",
        }
    }

    /// Whether the implementation for a routing step is available.
    fn configured(self) -> bool {
        matches!(
            self,
            Self::ImplementerCodexPlan
                | Self::PlannerCodexPlan
                | Self::ReviewerCodexPlan
                | Self::ImplementerClaude
                | Self::ReviewerOpenAiApi
                | Self::ReviewerClaudeApi
                | Self::ReviewerClaudePlan
                | Self::ReviewerDeepSeek
                | Self::ReviewerFireworks
                | Self::PlannerClaude
        )
    }
}

pub struct RoleStep {
    pub id: StepId,
    pub model: &'static str,
    pub simple_effort: &'static str,
    pub hard_effort: &'static str,
    pub account: AccountKind,
}

/// Implementer models and accounts, ordered by earliest known future weekly reset.
/// This table order breaks ties and orders unknown or expired reset readings.
pub const IMPLEMENTER_STEPS: &[RoleStep] = &[
    RoleStep {
        id: StepId::ImplementerCodexPlan,
        model: MODEL_GPT_6_2_SOL,
        simple_effort: ROLE_IMPLEMENTER_CODEX_EFFORT,
        hard_effort: ROLE_IMPLEMENTER_CODEX_EFFORT,
        account: AccountKind::CodexPlan,
    },
    RoleStep {
        id: StepId::ImplementerClaude,
        model: MODEL_SONNET,
        simple_effort: ROLE_IMPLEMENTER_SIMPLE_EFFORT,
        hard_effort: ROLE_IMPLEMENTER_HARD_EFFORT,
        account: AccountKind::ClaudePlan,
    },
];

/// Ordered reviewer models and accounts. This array is the only place the order lives: the resolver walks it front to back and nothing else depends on a step's position. To reorder, edit it and `reviewer_steps_keep_the_intended_order`.
pub const REVIEWER_STEPS: &[RoleStep] = &[
    RoleStep {
        id: StepId::ReviewerOpenAiApi,
        model: MODEL_GPT_6_LUNA,
        simple_effort: ROLE_REVIEWER_LUNA_EFFORT,
        hard_effort: ROLE_REVIEWER_LUNA_EFFORT,
        account: AccountKind::OpenAiApi,
    },
    RoleStep {
        id: StepId::ReviewerClaudeApi,
        model: MODEL_HAIKU,
        simple_effort: ROLE_REVIEWER_HAIKU_EFFORT,
        hard_effort: ROLE_REVIEWER_HAIKU_EFFORT,
        account: AccountKind::ClaudeApi,
    },
    RoleStep {
        id: StepId::ReviewerCodexPlan,
        model: MODEL_GPT_6_LUNA,
        simple_effort: ROLE_REVIEWER_LUNA_EFFORT,
        hard_effort: ROLE_REVIEWER_LUNA_EFFORT,
        account: AccountKind::CodexPlan,
    },
    RoleStep {
        id: StepId::ReviewerDeepSeek,
        model: MODEL_DEEPSEEK_V41_FLASH,
        simple_effort: ROLE_REVIEWER_DEEPSEEK_EFFORT,
        hard_effort: ROLE_REVIEWER_DEEPSEEK_EFFORT,
        account: AccountKind::DeepSeek,
    },
    RoleStep {
        id: StepId::ReviewerFireworks,
        model: MODEL_DEEPSEEK_V41_FLASH_FIREWORKS,
        simple_effort: ROLE_REVIEWER_DEEPSEEK_FIREWORKS_EFFORT,
        hard_effort: ROLE_REVIEWER_DEEPSEEK_FIREWORKS_EFFORT,
        account: AccountKind::Fireworks,
    },
    RoleStep {
        id: StepId::ReviewerClaudePlan,
        model: MODEL_HAIKU,
        simple_effort: ROLE_REVIEWER_HAIKU_EFFORT,
        hard_effort: ROLE_REVIEWER_HAIKU_EFFORT,
        account: AccountKind::ClaudePlan,
    },
];

/// Planner models and accounts, ordered by earliest known future weekly reset like the
/// implementer steps. This table order breaks ties and orders unknown or expired reset
/// readings, so Opus wins them.
pub const PLANNER_STEPS: &[RoleStep] = &[
    RoleStep {
        id: StepId::PlannerClaude,
        model: MODEL_OPUS,
        simple_effort: ROLE_PLANNER_EFFORT,
        hard_effort: ROLE_PLANNER_EFFORT,
        account: AccountKind::ClaudePlan,
    },
    RoleStep {
        id: StepId::PlannerCodexPlan,
        model: MODEL_GPT_6_3_ASTRA,
        simple_effort: ROLE_PLANNER_EFFORT,
        hard_effort: ROLE_PLANNER_EFFORT,
        account: AccountKind::CodexPlan,
    },
];

/// Whether a role picks between its Claude and Codex plan steps by earliest weekly reset.
/// Implementers skip the comparison while `IMPLEMENTER_PREFER_CODEX_PLAN` is on.
fn orders_by_reset(role: Role, prefer_codex: bool) -> bool {
    match role {
        Role::Implementer => !prefer_codex,
        Role::Planner => true,
        Role::Reviewer => false,
    }
}

pub fn steps(role: Role) -> &'static [RoleStep] {
    match role {
        Role::Implementer => IMPLEMENTER_STEPS,
        Role::Reviewer => REVIEWER_STEPS,
        Role::Planner => PLANNER_STEPS,
    }
}

/// One account's current allowance readings. Missing readings count as available for plan
/// accounts; a reading past its reset counts as available.
#[derive(Debug, Clone, PartialEq)]
pub struct AccountReading {
    pub account: AccountKind,
    pub weekly_used_percent: Option<f64>,
    pub weekly_resets_at: Option<i64>,
    /// Read only for the Codex plan, whose short window can run out while the week has room.
    pub five_hour_used_percent: Option<f64>,
    pub five_hour_resets_at: Option<i64>,
}

/// A provider billing account with its own open-chat and reviewer caps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderGroup {
    CodexPlan,
    ClaudePlanA,
    ClaudePlanB,
    LunaApi,
    HaikuApiA,
    HaikuApiB,
    DsfApi,
    DsfFireworks,
}

impl ProviderGroup {
    pub const ALL: [Self; 8] = [
        Self::CodexPlan,
        Self::ClaudePlanA,
        Self::ClaudePlanB,
        Self::LunaApi,
        Self::HaikuApiA,
        Self::HaikuApiB,
        Self::DsfApi,
        Self::DsfFireworks,
    ];

    pub fn account(self) -> AccountKind {
        match self {
            Self::CodexPlan => AccountKind::CodexPlan,
            Self::ClaudePlanA | Self::ClaudePlanB => AccountKind::ClaudePlan,
            Self::LunaApi => AccountKind::OpenAiApi,
            Self::HaikuApiA | Self::HaikuApiB => AccountKind::ClaudeApi,
            Self::DsfApi => AccountKind::DeepSeek,
            Self::DsfFireworks => AccountKind::Fireworks,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::CodexPlan => "The Codex plan group",
            Self::ClaudePlanA => "Claude plan account A",
            Self::ClaudePlanB => "Claude plan account B",
            Self::LunaApi => "The Luna API group",
            Self::HaikuApiA => "Haiku API account A",
            Self::HaikuApiB => "Haiku API account B",
            Self::DsfApi => "The DSF API group",
            Self::DsfFireworks => "The DSF Fireworks group",
        }
    }

    pub fn cap(self) -> usize {
        match self {
            Self::CodexPlan => MAX_OPEN_CODEX_PLAN_AGENTS,
            Self::ClaudePlanA | Self::ClaudePlanB => MAX_OPEN_CLAUDE_PLAN_AGENTS,
            Self::LunaApi => OPENAI_API_MAX_ACTIVE_REVIEWERS,
            Self::HaikuApiA | Self::HaikuApiB => MAX_OPEN_HAIKU_API_AGENTS,
            Self::DsfApi => MAX_OPEN_DSF_API_AGENTS,
            Self::DsfFireworks => MAX_OPEN_DSF_FIREWORKS_AGENTS,
        }
    }
}

/// Open sessions by their current provider account. Enabled lists affect routing only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderCounts {
    pub open: [usize; ProviderGroup::ALL.len()],
    pub reviewers: [usize; ProviderGroup::ALL.len()],
    pub enabled_plan: [bool; 2],
    pub enabled_api: [bool; 2],
    pub unavailable_plan: [bool; 2],
    pub unavailable_api: [bool; 2],
}

impl Default for ProviderCounts {
    fn default() -> Self {
        Self {
            open: [0; ProviderGroup::ALL.len()],
            reviewers: [0; ProviderGroup::ALL.len()],
            enabled_plan: [true, false],
            enabled_api: [true, false],
            unavailable_plan: [false; 2],
            unavailable_api: [false; 2],
        }
    }
}

/// Added once to a refusal caused by a full provider cap, so the agent knows how to free a slot.
pub const CAP_ADVICE: &str = "To free a slot, use list_peers and inspect_peer to find chats that have sat idle for a long time, and subagents that have stopped responding and may have fallen over (a failed or stuck turn, no recent events). If one's work is finished, can be resumed later, or is lost to a failure, save any progress worth keeping to durable storage first (a file in the repository, a note or a tracker item), then archive it with archive_peer. Archiving stops a chat, so never archive one that is still working normally, and use ask to check with the owner when you are not sure.";

/// Whether a step rejection came from a full provider cap rather than credit or allowance.
pub fn is_cap_reason(reason: &str) -> bool {
    reason.contains(" open across ")
}

impl ProviderCounts {
    pub fn add(&mut self, group: ProviderGroup) {
        self.open[group as usize] += 1;
    }
    pub fn add_reviewer(&mut self, group: ProviderGroup) {
        self.reviewers[group as usize] += 1;
    }
    pub fn count(self, group: ProviderGroup) -> usize {
        self.open[group as usize]
    }

    pub fn reviewer_rejection(self, group: ProviderGroup) -> Option<String> {
        let count = self.reviewers[group as usize];
        (count >= MAX_OPEN_REVIEWERS_PER_PROVIDER).then(|| {
            format!(
                "{} already has {count} of {} reviewers open across every chat.",
                group.label(),
                MAX_OPEN_REVIEWERS_PER_PROVIDER
            )
        })
    }

    pub fn rejection(self, group: ProviderGroup) -> Option<String> {
        let count = self.count(group);
        let cap = group.cap();
        (count >= cap).then(|| {
            format!(
                "{} has {count} of {cap} chats open across all chats, counting owner chats.",
                group.label()
            )
        })
    }

    pub fn spawn_rejection(self, group: ProviderGroup, reviewer: bool) -> Option<String> {
        self.rejection(group)
            .or_else(|| reviewer.then(|| self.reviewer_rejection(group)).flatten())
    }

    /// A role step is full only when every enabled account for that step is full.
    fn route_rejection(self, account: AccountKind, reviewer: bool) -> Option<String> {
        let mut reasons = Vec::new();
        for group in ProviderGroup::ALL {
            let enabled = match group {
                ProviderGroup::ClaudePlanA => self.enabled_plan[0],
                ProviderGroup::ClaudePlanB => self.enabled_plan[1],
                ProviderGroup::HaikuApiA => self.enabled_api[0],
                ProviderGroup::HaikuApiB => self.enabled_api[1],
                _ => true,
            };
            if group.account() != account || !enabled {
                continue;
            }
            if let Some(reason) = self.spawn_rejection(group, reviewer) {
                reasons.push(reason);
                continue;
            }
            let unavailable = match group {
                ProviderGroup::ClaudePlanA => self.unavailable_plan[0],
                ProviderGroup::ClaudePlanB => self.unavailable_plan[1],
                ProviderGroup::HaikuApiA => self.unavailable_api[0],
                ProviderGroup::HaikuApiB => self.unavailable_api[1],
                _ => false,
            };
            if unavailable {
                let resource = if account == AccountKind::ClaudePlan {
                    "plan allowance"
                } else {
                    "API credit"
                };
                reasons.push(format!("{} has no available {resource}. Wait for its quota reset or use another account.", group.label()));
            } else {
                return None;
            }
        }
        if reasons.is_empty() && matches!(account, AccountKind::ClaudePlan | AccountKind::ClaudeApi)
        {
            return Some(format!(
                "No {} accounts are enabled. Enable an account before starting another chat.",
                account.label()
            ));
        }
        (!reasons.is_empty()).then(|| reasons.join(" "))
    }
}

/// Measured API load, supplied by the caller to keep routing free of I/O.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ApiHeadroom {
    pub recent_tokens: u64,
    pub projected_tokens: u64,
    pub active_reviewers: usize,
}

impl ApiHeadroom {
    fn reason(self) -> Result<String, String> {
        let total = self.recent_tokens.saturating_add(self.projected_tokens);
        let budget = OPENAI_API_TPM_LIMIT as f64 * OPENAI_API_TPM_BUDGET;
        if total as f64 >= budget {
            return Err(format!(
                "OpenAI API used {} tokens in the last minute plus {} projected tokens, about {:.1}M of its {:.1}M-token spawn budget. Wait for API headroom or let the reviewer fall back to Haiku on the Claude API.",
                self.recent_tokens,
                self.projected_tokens,
                total as f64 / 1_000_000.0,
                budget / 1_000_000.0
            ));
        }
        if self.active_reviewers >= OPENAI_API_MAX_ACTIVE_REVIEWERS {
            return Err(format!(
                "OpenAI API has {} active reviewers, at or above its cap of {}. Wait for a reviewer to become idle or let the reviewer fall back to Haiku on the Claude API.",
                self.active_reviewers, OPENAI_API_MAX_ACTIVE_REVIEWERS
            ));
        }
        Ok(format!(
            "OpenAI API has {} recent tokens plus {} projected tokens below its {:.1}M-token spawn budget, and {} active reviewers below its cap of {}.",
            self.recent_tokens,
            self.projected_tokens,
            budget / 1_000_000.0,
            self.active_reviewers,
            OPENAI_API_MAX_ACTIVE_REVIEWERS
        ))
    }
}

/// Recognize a provider tokens-per-minute rejection, excluding request-rate limits.
pub fn is_api_tpm_rate_limit(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    text.contains("rate limit") && text.contains("tokens per min") && text.contains("(tpm)")
}

/// Claude plan limits, as reported in provider error envelopes. Ordinary rate limiting
/// and assistant prose must never reach this classifier as a provider failure.
pub fn is_claude_usage_limit(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    [
        "you've hit your limit",
        "you have hit your limit",
        "usage limit",
        "weekly limit",
        "weekly allowance",
        "rate_limit_error",
    ]
    .iter()
    .any(|needle| text.contains(needle))
}

/// Which allowance window a Claude usage-limit message names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaudeLimitWindow {
    FiveHour,
    Weekly,
    /// The message names no window, as in "You've hit your limit". The weekly reading decides.
    Unknown,
}

/// The window a Claude usage-limit message names. A window counts only when it is attached to
/// a limit word within two words ("weekly limit", "7-day usage limit", "5-hour limit",
/// "session limit"), never as a bare word, so "weekly maintenance" and "Weekly usage 60%" name
/// nothing. Phrases match whole words ("15 hours", "25 hour" and "17 days" are not windows),
/// and a message naming both windows is unknown. Only a weekly limit moves a chat to another
/// account; the five-hour window passes on its own.
pub fn claude_limit_window(text: &str) -> ClaudeLimitWindow {
    let text = text.to_ascii_lowercase();
    let words: Vec<&str> = text
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let limit_word = |word: &&str| matches!(*word, "limit" | "limits" | "allowance" | "quota");
    // True when `phrase` appears whole and a limit word follows within two more words.
    let limited = |phrases: &[&[&str]]| {
        phrases.iter().any(|phrase| {
            words.windows(phrase.len()).enumerate().any(|(at, window)| {
                window == *phrase && words.iter().skip(at + phrase.len()).take(2).any(limit_word)
            })
        })
    };
    let five_hour = limited(&[
        &["5", "hour"],
        &["5", "hours"],
        &["five", "hour"],
        &["five", "hours"],
        &["5h"],
        &["session"],
    ]);
    let weekly = limited(&[
        &["weekly"],
        &["7", "day"],
        &["7", "days"],
        &["seven", "day"],
    ]);
    match (five_hour, weekly) {
        (true, false) => ClaudeLimitWindow::FiveHour,
        (false, true) => ClaudeLimitWindow::Weekly,
        _ => ClaudeLimitWindow::Unknown,
    }
}

/// A step a provider quota or billing rejection marked exhausted until this Unix second.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExhaustedStep {
    pub step: StepId,
    pub until: i64,
}

/// Whether a provider error is a quota or billing rejection rather than a rate limit. Only
/// named billing phrases count, and a limit with a time window ("per minute", TPM) is always a
/// passing rate limit, because a match marks the account until its monthly reset.
pub fn is_provider_exhaustion(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    let windowed = [
        "per minute",
        "per-minute",
        "per min",
        "per second",
        "per-second",
        "per hour",
        "per-hour",
        "(rpm)",
        "(tpm)",
    ]
    .iter()
    .any(|needle| text.contains(needle));
    if windowed {
        return false;
    }
    [
        "insufficient_quota",
        "insufficient quota",
        "exceeded your current quota",
        "quota exceeded",
        "quota has been exceeded",
        "out of quota",
        "monthly quota",
        "billing hard limit",
        "billing_hard_limit",
        "insufficient balance",
        "insufficient_balance",
        "insufficient credits",
        "not enough credits",
        "out of credits",
        "credit balance is too low",
        "credit limit reached",
        "payment required",
        "status 402",
        "402 status code",
        "http 402",
        // Fireworks pauses requests at its monthly spend limit or with no credits. Its docs
        // do not quote the error text, so these phrases are unconfirmed against a live 402.
        "spend limit",
        "spending limit",
        "account is suspended",
        "account suspended",
    ]
    .iter()
    .any(|needle| text.contains(needle))
}

/// When the OpenAI API credit next resets: the start of OPENAI_API_CREDIT_RESET_DAY (UTC),
/// or the month's last day when the month is shorter.
pub fn openai_api_reset_at(now: i64) -> i64 {
    credit_reset_at(now, OPENAI_API_CREDIT_RESET_DAY)
}

/// The monthly credit grant day (UTC) of a Claude API account. An unknown key, such as an
/// older account-less role mark, uses account A's day.
pub fn claude_api_reset_day(account: &str) -> u32 {
    if account == CLAUDE_ACCOUNT_KEY_API_B {
        ANTHROPIC_API_CREDIT_RESET_DAY_B
    } else {
        ANTHROPIC_API_CREDIT_RESET_DAY_A
    }
}

/// Next credit grant of a Claude Platform API account, in UTC.
pub fn claude_api_reset_at(account: &str, now: i64) -> i64 {
    credit_reset_at(now, claude_api_reset_day(account))
}

fn credit_reset_at(now: i64, reset_day: u32) -> i64 {
    let days = now.div_euclid(86_400);
    let (mut year, mut month, _) = civil_from_days(days);
    let day = reset_day.min(days_in_month(year, month));
    let mut reset = days_from_civil(year, month, day) * 86_400;
    if reset <= now {
        month += 1;
        if month == 13 {
            month = 1;
            year += 1;
        }
        reset = days_from_civil(year, month, reset_day.min(days_in_month(year, month))) * 86_400;
    }
    reset
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(year) => 29,
        2 => 28,
        _ => 0,
    }
}

fn is_leap(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

/// Days since 1970-01-01 from a proleptic Gregorian date (Howard Hinnant's algorithm).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month_index = if month > 2 { month - 3 } else { month + 9 } as i64;
    let day_of_year = (153 * month_index + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The inverse of `days_from_civil`.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let days = days + 719_468;
    let era = if days >= 0 { days } else { days - 146_096 } / 146_097;
    let day_of_era = days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_index + 2) / 5 + 1) as u32;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChosenRoute {
    pub account_key: Option<&'static str>,
    pub role: Role,
    pub difficulty: Difficulty,
    pub step: StepId,
    pub model: &'static str,
    pub effort: &'static str,
    pub account: AccountKind,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StepRejection {
    pub step: StepId,
    pub model: &'static str,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum RouteOutcome {
    Chosen(ChosenRoute),
    Exhausted(Vec<StepRejection>),
}

/// Resolve a role to one model, effort and account, or explain why every step is unavailable.
pub fn resolve(
    role: Role,
    difficulty: Difficulty,
    readings: &[AccountReading],
    exhausted: &[ExhaustedStep],
    headroom: ApiHeadroom,
    now: i64,
) -> RouteOutcome {
    resolve_with_groups(
        role,
        difficulty,
        readings,
        exhausted,
        headroom,
        now,
        ProviderCounts::default(),
    )
}

#[cfg(test)]
fn resolve_with(
    role: Role,
    difficulty: Difficulty,
    readings: &[AccountReading],
    exhausted: &[ExhaustedStep],
    headroom: ApiHeadroom,
    now: i64,
    (configured, codex_enabled, openai_enabled): (impl Fn(StepId) -> bool, bool, bool),
) -> RouteOutcome {
    resolve_core(
        role,
        difficulty,
        readings,
        exhausted,
        headroom,
        now,
        (
            configured,
            codex_enabled,
            openai_enabled,
            ProviderCounts::default(),
            false,
        ),
    )
}

/// Whether a step's model is in `PARKED_MODELS`, which takes the step out of service.
fn step_parked(id: StepId) -> bool {
    IMPLEMENTER_STEPS
        .iter()
        .chain(REVIEWER_STEPS)
        .chain(PLANNER_STEPS)
        .filter(|step| step.id == id)
        .any(|step| PARKED_MODELS.iter().any(|parked| parked.id == step.model))
}

/// Resolve with global provider reservations in addition to allowance and API headroom.
pub fn resolve_with_groups(
    role: Role,
    difficulty: Difficulty,
    readings: &[AccountReading],
    exhausted: &[ExhaustedStep],
    headroom: ApiHeadroom,
    now: i64,
    counts: ProviderCounts,
) -> RouteOutcome {
    resolve_core(
        role,
        difficulty,
        readings,
        exhausted,
        headroom,
        now,
        (
            |id: StepId| id.configured() && !step_parked(id),
            CODEX_PLAN_ROUTING_ENABLED,
            OPENAI_API_ROUTING_ENABLED,
            counts,
            IMPLEMENTER_PREFER_CODEX_PLAN,
        ),
    )
}

fn resolve_core(
    role: Role,
    difficulty: Difficulty,
    readings: &[AccountReading],
    exhausted: &[ExhaustedStep],
    headroom: ApiHeadroom,
    now: i64,
    (configured, codex_enabled, openai_enabled, counts, prefer_codex): (
        impl Fn(StepId) -> bool,
        bool,
        bool,
        ProviderCounts,
        bool,
    ),
) -> RouteOutcome {
    let mut rejections = Vec::new();
    let mut ordered: Vec<_> = steps(role).iter().collect();
    if orders_by_reset(role, prefer_codex) {
        ordered.sort_by_key(|step| future_reset(readings, step.account, now).unwrap_or(i64::MAX));
    }
    for step in ordered {
        let disabled = match step.id {
            StepId::ImplementerCodexPlan | StepId::PlannerCodexPlan | StepId::ReviewerCodexPlan
                if !codex_enabled =>
            {
                Some("CODEX_PLAN_ROUTING_ENABLED")
            }
            StepId::ReviewerOpenAiApi if !openai_enabled => Some("OPENAI_API_ROUTING_ENABLED"),
            _ => None,
        };
        if let Some(flag) = disabled {
            rejections.push(StepRejection {
                step: step.id,
                model: step.model,
                reason: format!("The {} step is disabled by {flag}.", step.id.label()),
            });
            continue;
        }
        let effort = if role != Role::Implementer {
            step.hard_effort
        } else {
            match difficulty {
                Difficulty::Simple => step.simple_effort,
                Difficulty::Hard => step.hard_effort,
            }
        };
        if !configured(step.id) {
            rejections.push(StepRejection {
                step: step.id,
                model: step.model,
                reason: format!(
                    "The {} step is not configured yet or its model is parked.",
                    step.id.label()
                ),
            });
            continue;
        }
        if let Some(reason) = counts.route_rejection(step.account, role == Role::Reviewer) {
            rejections.push(StepRejection {
                step: step.id,
                model: step.model,
                reason,
            });
            continue;
        }
        if let Some(mark) = exhausted
            .iter()
            .find(|mark| mark.step == step.id && mark.until > now)
        {
            rejections.push(StepRejection {
                step: step.id,
                model: step.model,
                reason: format!(
                    "The {} step is marked exhausted until Unix time {}.",
                    step.id.label(),
                    mark.until
                ),
            });
            continue;
        }
        let reading = readings
            .iter()
            .find(|reading| reading.account == step.account);
        let reason = match step.id {
            StepId::ImplementerCodexPlan | StepId::PlannerCodexPlan | StepId::ReviewerCodexPlan => {
                codex_five_hour_check(reading, now)
                    .and_then(|()| weekly_plan_reason(step.account, reading, now, None))
            }
            StepId::ImplementerClaude | StepId::PlannerClaude => {
                weekly_plan_reason(step.account, reading, now, None)
            }
            StepId::ReviewerClaudePlan => weekly_plan_reason(
                step.account,
                reading,
                now,
                Some(ROLE_REVIEWER_CLAUDE_PLAN_MAX_WEEKLY_PERCENT),
            ),
            // Kept only to read old receipts; no role chain contains them.
            StepId::ImplementerCodexCredits | StepId::ImplementerDeepSeek => continue,
            StepId::ReviewerDeepSeek | StepId::ReviewerFireworks => {
                Ok(format!("{} has no allowance window.", step.id.label()))
            }
            StepId::ReviewerOpenAiApi => headroom.reason(),
            StepId::ReviewerClaudeApi => {
                Ok("Claude API credit has no active quota or billing exhaustion mark.".into())
            }
        };
        match reason {
            Ok(reason) => {
                let reason = if role != Role::Reviewer {
                    format!(
                        "{} {reason}",
                        reset_reason(
                            step.account,
                            readings,
                            now,
                            rejections.is_empty(),
                            role == Role::Implementer && prefer_codex,
                        )
                    )
                } else {
                    reason
                };
                let reason = rejections
                    .iter()
                    .map(|rejection| rejection.reason.as_str())
                    .chain(std::iter::once(reason.as_str()))
                    .collect::<Vec<_>>()
                    .join(" ");
                return RouteOutcome::Chosen(ChosenRoute {
                    account_key: None,
                    role,
                    difficulty,
                    step: step.id,
                    model: step.model,
                    effort,
                    account: step.account,
                    reason,
                });
            }
            Err(reason) => rejections.push(StepRejection {
                step: step.id,
                model: step.model,
                reason,
            }),
        }
    }
    RouteOutcome::Exhausted(rejections)
}

fn future_reset(readings: &[AccountReading], account: AccountKind, now: i64) -> Option<i64> {
    readings
        .iter()
        .find(|reading| reading.account == account)
        .and_then(|reading| reading.weekly_resets_at)
        .filter(|reset| *reset > now)
}

fn reset_reason(
    chosen: AccountKind,
    readings: &[AccountReading],
    now: i64,
    first: bool,
    prefer_codex: bool,
) -> String {
    let other = if chosen == AccountKind::CodexPlan {
        AccountKind::ClaudePlan
    } else {
        AccountKind::CodexPlan
    };
    let describe = |account: AccountKind| match future_reset(readings, account, now) {
        Some(reset) => {
            let hours = reset.saturating_sub(now) / 3600;
            format!(
                "{} resets in {}d {}h",
                account.label(),
                hours / 24,
                hours % 24
            )
        }
        None => format!(
            "{} has an unknown or expired reset reading",
            account.label()
        ),
    };
    let why = if !first {
        "The earlier step is unavailable"
    } else if prefer_codex && chosen == AccountKind::CodexPlan {
        "IMPLEMENTER_PREFER_CODEX_PLAN puts the Codex plan first"
    } else if future_reset(readings, chosen, now) == future_reset(readings, other, now) {
        "Table order breaks the reset tie"
    } else {
        "The earliest known future reset takes priority"
    };
    format!("{}; {}. {why}.", describe(chosen), describe(other))
}

/// The reviewer steps web_search walks, in `REVIEWER_STEPS` order. The DeepSeek and Fireworks
/// steps have no search, so they are skipped.
pub fn search_steps() -> impl Iterator<Item = &'static RoleStep> {
    REVIEWER_STEPS.iter().filter(|step| {
        !matches!(
            step.id,
            StepId::ReviewerDeepSeek | StepId::ReviewerFireworks
        )
    })
}

/// Whether a reviewer step may run a web search now, with the routing flags passed in so tests
/// can inject them. It applies the resolver's checks that fit a search: routing flag, parked
/// model, unexpired exhaustion mark, and the Codex plan's five-hour and weekly readings. Open
/// chat and per-provider reviewer caps do not apply, because a search is not a chat. The Claude
/// plan ceiling and Claude API credit pick an account, so the caller checks those per account;
/// the OpenAI API headroom accounting is left alone. The error is a plain-English reason.
pub fn search_step_gate(
    id: StepId,
    readings: &[AccountReading],
    exhausted: &[ExhaustedStep],
    now: i64,
    (codex_enabled, openai_enabled): (bool, bool),
) -> Result<(), String> {
    let label = id.label();
    let flag = match id {
        StepId::ReviewerCodexPlan if !codex_enabled => Some("CODEX_PLAN_ROUTING_ENABLED"),
        StepId::ReviewerOpenAiApi if !openai_enabled => Some("OPENAI_API_ROUTING_ENABLED"),
        _ => None,
    };
    if let Some(flag) = flag {
        return Err(format!("The {label} step is disabled by {flag}."));
    }
    if !id.configured() || step_parked(id) {
        return Err(format!(
            "The {label} step is not configured yet or its model is parked."
        ));
    }
    if let Some(mark) = exhausted
        .iter()
        .find(|mark| mark.step == id && mark.until > now)
    {
        return Err(format!(
            "The {label} step is marked exhausted until Unix time {}.",
            mark.until
        ));
    }
    if id == StepId::ReviewerCodexPlan {
        let reading = readings
            .iter()
            .find(|reading| reading.account == AccountKind::CodexPlan);
        codex_five_hour_check(reading, now)?;
        weekly_plan_reason(AccountKind::CodexPlan, reading, now, None)?;
    }
    Ok(())
}

/// Refuse the Codex plan while its five-hour window is at or past
/// `CODEX_PLAN_MAX_FIVE_HOUR_PERCENT` and has not reset. Codex rejects every turn until then,
/// so routing there would start reviewers that fail at once.
fn codex_five_hour_check(reading: Option<&AccountReading>, now: i64) -> Result<(), String> {
    let Some(reading) = reading else {
        return Ok(());
    };
    // A reading with no reset time cannot expire, so it never blocks; the next Codex reading
    // replaces it.
    match (reading.five_hour_used_percent, reading.five_hour_resets_at) {
        (Some(used), Some(reset)) if used >= CODEX_PLAN_MAX_FIVE_HOUR_PERCENT && reset > now => {
            Err(format!(
                "The Codex plan five-hour window is {used:.1}% used, at or past the {CODEX_PLAN_MAX_FIVE_HOUR_PERCENT}% routing allows, until it resets at Unix time {reset}."
            ))
        }
        _ => Ok(()),
    }
}

fn weekly_plan_reason(
    account: AccountKind,
    reading: Option<&AccountReading>,
    now: i64,
    reviewer_ceiling: Option<f64>,
) -> Result<String, String> {
    let label = account.label();
    let Some(reading) = reading else {
        return Ok(format!(
            "The {label} has no reading, which counts as available."
        ));
    };
    if reading.weekly_resets_at.is_some_and(|reset| reset <= now) {
        return Ok(format!(
            "The {label} reading is past its reset, which counts as available."
        ));
    }
    // A Claude account keeps its last few percent for the chats already running on it.
    let limit = if account == AccountKind::ClaudePlan {
        100.0 - CLAUDE_ACCOUNT_CUTOFF_PERCENT
    } else {
        100.0
    };
    let limit = reviewer_ceiling.map_or(limit, |ceiling| limit.min(ceiling));
    match reading.weekly_used_percent {
        None => Ok(format!(
            "The {label} has no weekly reading, which counts as available."
        )),
        Some(used) if used < limit => {
            Ok(format!("The {label} weekly allowance is {used:.1}% used."))
        }
        Some(used) if used < 100.0 && reviewer_ceiling.is_some_and(|c| used >= c) => Err(format!(
            "The {label} weekly allowance is {used:.1}% used, at or past the {}% a plan reviewer may use, so other Claude work keeps the rest.",
            reviewer_ceiling.unwrap_or_default()
        )),
        Some(used) if used < 100.0 => Err(format!(
            "The {label} weekly allowance is {used:.1}% used, past the {CLAUDE_ACCOUNT_CUTOFF_PERCENT}% kept for chats already running on it."
        )),
        Some(used) => Err(format!(
            "The {label} weekly allowance is {used:.1}% used and has not reset."
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_configured(_: StepId) -> bool {
        true
    }

    /// Routing with the Codex plan and Luna API steps switched on and Codex preferred, so
    /// their logic stays tested while the shipped flags park them. Shadows `super::resolve`.
    pub(super) fn resolve(
        role: Role,
        difficulty: Difficulty,
        readings: &[AccountReading],
        exhausted: &[ExhaustedStep],
        headroom: ApiHeadroom,
        now: i64,
    ) -> RouteOutcome {
        resolve_with_groups(
            role,
            difficulty,
            readings,
            exhausted,
            headroom,
            now,
            ProviderCounts::default(),
        )
    }

    /// `super::resolve_with_groups` with the Codex and Luna steps switched on.
    pub(super) fn resolve_with_groups(
        role: Role,
        difficulty: Difficulty,
        readings: &[AccountReading],
        exhausted: &[ExhaustedStep],
        headroom: ApiHeadroom,
        now: i64,
        counts: ProviderCounts,
    ) -> RouteOutcome {
        resolve_core(
            role,
            difficulty,
            readings,
            exhausted,
            headroom,
            now,
            (StepId::configured, true, true, counts, true),
        )
    }

    #[test]
    fn shipped_routing_rotates_implementers_and_planners_across_the_plans() {
        // Each role takes the plan that resets first, with the shipped flags and no parked step.
        for (codex_reset, claude_reset, implementer, planner) in [
            (2000, 3000, MODEL_GPT_6_2_SOL, MODEL_GPT_6_3_ASTRA),
            (3000, 2000, MODEL_SONNET, MODEL_OPUS),
        ] {
            let readings = [
                reading(AccountKind::CodexPlan, Some(0.0), Some(codex_reset)),
                reading(AccountKind::ClaudePlan, Some(0.0), Some(claude_reset)),
            ];
            for difficulty in [Difficulty::Simple, Difficulty::Hard] {
                let RouteOutcome::Chosen(route) = super::resolve(
                    Role::Implementer,
                    difficulty,
                    &readings,
                    &[],
                    ApiHeadroom::default(),
                    1000,
                ) else {
                    panic!("implementer should route");
                };
                assert_eq!(route.model, implementer);
            }
            let RouteOutcome::Chosen(route) = super::resolve(
                Role::Planner,
                Difficulty::Simple,
                &readings,
                &[],
                ApiHeadroom::default(),
                1000,
            ) else {
                panic!("planner should route");
            };
            assert_eq!(route.model, planner);
            assert_eq!(route.effort, ROLE_PLANNER_EFFORT);
        }
        let readings = [
            reading(AccountKind::CodexPlan, Some(0.0), Some(2000)),
            reading(AccountKind::ClaudePlan, Some(0.0), Some(3000)),
        ];
        let RouteOutcome::Chosen(route) = super::resolve(
            Role::Reviewer,
            Difficulty::Simple,
            &readings,
            &[],
            ApiHeadroom::default(),
            1000,
        ) else {
            panic!("reviewer should route to Luna on the API credit");
        };
        assert_eq!(
            (route.step, route.model),
            (StepId::ReviewerOpenAiApi, MODEL_GPT_6_LUNA)
        );
        for id in [MODEL_GPT_6_2_SOL, MODEL_GPT_6_3_ASTRA, MODEL_GPT_6_LUNA] {
            assert!(MODELS.iter().any(|m| m.id == id), "{id}");
            assert!(PARKED_MODELS.iter().all(|m| m.id != id), "{id}");
        }
        for id in [MODEL_GPT_6_2_ASTRA, MODEL_GPT_6_1_SOL, MODEL_GPT_6_1_TERRA] {
            assert!(MODELS.iter().all(|m| m.id != id), "{id}");
            assert!(PARKED_MODELS.iter().any(|m| m.id == id), "{id}");
        }
        for step in IMPLEMENTER_STEPS.iter().chain(PLANNER_STEPS) {
            assert!(!step_parked(step.id), "{:?}", step.id);
        }
    }

    #[test]
    fn model_labels_stay_unique_across_the_catalog_and_parked_models() {
        let mut labels: Vec<_> = MODELS
            .iter()
            .chain(PARKED_MODELS)
            .map(|model| model.label)
            .collect();
        labels.sort_unstable();
        let total = labels.len();
        labels.dedup();
        assert_eq!(labels.len(), total);
        assert_eq!(model_label(MODEL_GPT_6_3_ASTRA), "astra");
        assert_eq!(model_label(MODEL_GPT_6_2_ASTRA), "astra-6.2");
    }

    fn reading(account: AccountKind, used: Option<f64>, reset: Option<i64>) -> AccountReading {
        AccountReading {
            account,
            weekly_used_percent: used,
            weekly_resets_at: reset,
            five_hour_used_percent: None,
            five_hour_resets_at: None,
        }
    }

    #[test]
    fn implementer_reset_order_and_fallthrough() {
        for (codex_reset, claude_reset, codex_used, claude_used, mark, expected) in [
            (
                Some(2000),
                Some(3000),
                0.0,
                0.0,
                None,
                AccountKind::CodexPlan,
            ),
            (
                Some(3000),
                Some(2000),
                0.0,
                0.0,
                None,
                AccountKind::ClaudePlan,
            ),
            (
                Some(3000),
                Some(2000),
                0.0,
                98.0,
                None,
                AccountKind::CodexPlan,
            ),
            (
                Some(2000),
                Some(3000),
                100.0,
                0.0,
                None,
                AccountKind::ClaudePlan,
            ),
            (
                Some(3000),
                Some(2000),
                0.0,
                0.0,
                Some(StepId::ImplementerClaude),
                AccountKind::CodexPlan,
            ),
            (None, Some(2000), 0.0, 0.0, None, AccountKind::ClaudePlan),
            (Some(2000), None, 0.0, 0.0, None, AccountKind::CodexPlan),
            (
                Some(1000),
                Some(2000),
                100.0,
                0.0,
                None,
                AccountKind::ClaudePlan,
            ),
            (
                Some(2000),
                Some(1000),
                0.0,
                100.0,
                None,
                AccountKind::CodexPlan,
            ),
            (
                Some(2000),
                Some(2000),
                0.0,
                0.0,
                None,
                AccountKind::CodexPlan,
            ),
            (None, None, 0.0, 0.0, None, AccountKind::CodexPlan),
        ] {
            let readings = [
                reading(AccountKind::CodexPlan, Some(codex_used), codex_reset),
                reading(AccountKind::ClaudePlan, Some(claude_used), claude_reset),
            ];
            let marks: Vec<_> = mark
                .into_iter()
                .map(|step| ExhaustedStep { step, until: 4000 })
                .collect();
            let RouteOutcome::Chosen(route) = resolve_with(
                Role::Implementer,
                Difficulty::Simple,
                &readings,
                &marks,
                ApiHeadroom::default(),
                1000,
                (StepId::configured, true, true),
            ) else {
                panic!()
            };
            assert_eq!(route.account, expected, "{readings:?}");
            assert!(route.reason.contains("reset"));
            // Reviewers ignore the reset comparison and start at their first step.
            let RouteOutcome::Chosen(route) = resolve(
                Role::Reviewer,
                Difficulty::Simple,
                &readings,
                &marks,
                ApiHeadroom::default(),
                1000,
            ) else {
                panic!()
            };
            assert_eq!(route.step, REVIEWER_STEPS[0].id);
        }
    }

    #[test]
    fn preferring_codex_ignores_an_earlier_claude_reset_until_codex_runs_out() {
        for (codex_used, mark, expected) in [
            (0.0, None, AccountKind::CodexPlan),
            (100.0, None, AccountKind::ClaudePlan),
            (
                0.0,
                Some(StepId::ImplementerCodexPlan),
                AccountKind::ClaudePlan,
            ),
        ] {
            let readings = [
                reading(AccountKind::CodexPlan, Some(codex_used), Some(5000)),
                reading(AccountKind::ClaudePlan, Some(0.0), Some(2000)),
            ];
            let marks: Vec<_> = mark
                .into_iter()
                .map(|step| ExhaustedStep { step, until: 4000 })
                .collect();
            let RouteOutcome::Chosen(route) = resolve(
                Role::Implementer,
                Difficulty::Simple,
                &readings,
                &marks,
                ApiHeadroom::default(),
                1000,
            ) else {
                panic!()
            };
            assert_eq!(route.account, expected, "{readings:?} {mark:?}");
            if expected == AccountKind::CodexPlan {
                assert!(route.reason.contains("IMPLEMENTER_PREFER_CODEX_PLAN"));
            } else {
                assert!(route.reason.contains("The earlier step is unavailable"));
            }
        }
    }

    #[test]
    fn routing_chains_walk_every_available_exhausted_and_disabled_step() {
        let now = 1000;
        let readings = [reading(AccountKind::CodexPlan, Some(0.0), Some(2000))];
        for (role, expected) in [
            (
                Role::Implementer,
                vec![StepId::ImplementerCodexPlan, StepId::ImplementerClaude],
            ),
            (
                Role::Reviewer,
                REVIEWER_STEPS.iter().map(|step| step.id).collect(),
            ),
        ] {
            assert_eq!(
                steps(role).iter().map(|step| step.id).collect::<Vec<_>>(),
                expected
            );
            for (codex, openai) in [(true, true), (false, true), (true, false), (false, false)] {
                let enabled = expected
                    .iter()
                    .copied()
                    .filter(|step| match step {
                        StepId::ImplementerCodexPlan | StepId::ReviewerCodexPlan => codex,
                        StepId::ReviewerOpenAiApi => openai,
                        _ => true,
                    })
                    .collect::<Vec<_>>();
                let mut marks = Vec::new();
                for step in enabled {
                    for difficulty in [Difficulty::Simple, Difficulty::Hard] {
                        let RouteOutcome::Chosen(route) = resolve_with(
                            role,
                            difficulty,
                            &readings,
                            &marks,
                            ApiHeadroom::default(),
                            now,
                            (all_configured, codex, openai),
                        ) else {
                            panic!()
                        };
                        assert_eq!(route.step, step);
                        assert_eq!(route.account, step.account());
                        if role == Role::Implementer {
                            assert_eq!(
                                route.effort,
                                if step == StepId::ImplementerCodexPlan {
                                    ROLE_IMPLEMENTER_CODEX_EFFORT
                                } else if difficulty == Difficulty::Simple {
                                    ROLE_IMPLEMENTER_SIMPLE_EFFORT
                                } else {
                                    ROLE_IMPLEMENTER_HARD_EFFORT
                                }
                            );
                        }
                        if !codex && role == Role::Implementer {
                            assert_eq!(
                                route
                                    .reason
                                    .matches("disabled by CODEX_PLAN_ROUTING_ENABLED")
                                    .count(),
                                1
                            );
                        }
                        let past_api = REVIEWER_STEPS.iter().position(|s| s.id == step)
                            > REVIEWER_STEPS
                                .iter()
                                .position(|s| s.id == StepId::ReviewerOpenAiApi);
                        if !openai && role == Role::Reviewer && past_api {
                            assert!(
                                route
                                    .reason
                                    .contains("disabled by OPENAI_API_ROUTING_ENABLED")
                            );
                        }
                    }
                    marks.push(ExhaustedStep {
                        step,
                        until: now + 10,
                    });
                }
                let RouteOutcome::Exhausted(reasons) = resolve_with(
                    role,
                    Difficulty::Simple,
                    &readings,
                    &marks,
                    ApiHeadroom::default(),
                    now,
                    (all_configured, codex, openai),
                ) else {
                    panic!()
                };
                assert_eq!(reasons.len(), expected.len());
            }
        }
        assert_eq!(Role::parse("grunt"), None);
    }

    #[test]
    fn planner_allowance_table() {
        // The Codex plan is spent, so only the Claude allowance decides.
        let codex_spent = reading(AccountKind::CodexPlan, Some(100.0), Some(5000));
        for (used, reset, available) in [
            (0.0, 2000, true),
            (97.9, 2000, true),
            (98.0, 2000, false),
            (98.5, 2000, false),
            (100.0, 2000, false),
            (100.0, 1000, true),
        ] {
            let result = resolve(
                Role::Planner,
                Difficulty::Simple,
                &[
                    codex_spent.clone(),
                    reading(AccountKind::ClaudePlan, Some(used), Some(reset)),
                ],
                &[],
                ApiHeadroom::default(),
                1000,
            );
            match result {
                RouteOutcome::Chosen(route) => {
                    assert!(available);
                    assert_eq!(route.model, MODEL_OPUS);
                    assert_eq!(route.effort, ROLE_PLANNER_EFFORT);
                    assert_eq!(route.account, AccountKind::ClaudePlan);
                    assert_eq!(route.step, StepId::PlannerClaude);
                }
                RouteOutcome::Exhausted(rejections) => {
                    assert!(!available);
                    assert_eq!(rejections.len(), PLANNER_STEPS.len());
                }
            }
        }
    }

    fn route_planner(readings: &[AccountReading], exhausted: &[ExhaustedStep]) -> RouteOutcome {
        resolve_core(
            Role::Planner,
            Difficulty::Simple,
            readings,
            exhausted,
            ApiHeadroom::default(),
            1000,
            (
                StepId::configured,
                true,
                true,
                ProviderCounts::default(),
                false,
            ),
        )
    }

    #[test]
    fn planners_take_the_plan_that_resets_first_and_fall_through() {
        let step_of = |outcome: RouteOutcome| match outcome {
            RouteOutcome::Chosen(route) => route,
            RouteOutcome::Exhausted(rejections) => panic!("{rejections:?}"),
        };
        let codex_first = [
            reading(AccountKind::CodexPlan, Some(10.0), Some(2000)),
            reading(AccountKind::ClaudePlan, Some(10.0), Some(3000)),
        ];
        let claude_first = [
            reading(AccountKind::CodexPlan, Some(10.0), Some(3000)),
            reading(AccountKind::ClaudePlan, Some(10.0), Some(2000)),
        ];
        // The earliest known future reset wins, whatever the table order is.
        let route = step_of(route_planner(&codex_first, &[]));
        assert_eq!(
            (route.step, route.model, route.effort, route.account),
            (
                StepId::PlannerCodexPlan,
                MODEL_GPT_6_3_ASTRA,
                ROLE_PLANNER_EFFORT,
                AccountKind::CodexPlan
            )
        );
        assert!(
            route
                .reason
                .contains("The earliest known future reset takes priority"),
            "{}",
            route.reason
        );
        let route = step_of(route_planner(&claude_first, &[]));
        assert_eq!(
            (route.step, route.model),
            (StepId::PlannerClaude, MODEL_OPUS)
        );
        // A tie and unknown readings keep table order.
        let first = PLANNER_STEPS[0].id;
        let tied = [
            reading(AccountKind::CodexPlan, Some(10.0), Some(2000)),
            reading(AccountKind::ClaudePlan, Some(10.0), Some(2000)),
        ];
        assert_eq!(step_of(route_planner(&tied, &[])).step, first);
        assert_eq!(step_of(route_planner(&[], &[])).step, first);
        // The plan that resets first falls through to the other when it is spent, marked
        // exhausted or in a full Codex five-hour window; the reason says why.
        let spent = [
            reading(AccountKind::CodexPlan, Some(100.0), Some(2000)),
            reading(AccountKind::ClaudePlan, Some(10.0), Some(3000)),
        ];
        let route = step_of(route_planner(&spent, &[]));
        assert_eq!(route.step, StepId::PlannerClaude);
        assert!(route.reason.contains("has not reset"), "{}", route.reason);
        assert!(route.reason.contains("The earlier step is unavailable"));
        let marked = [ExhaustedStep {
            step: StepId::PlannerCodexPlan,
            until: 9000,
        }];
        assert_eq!(
            step_of(route_planner(&codex_first, &marked)).step,
            StepId::PlannerClaude
        );
        let mut windowed = codex_first.clone();
        windowed[0].five_hour_used_percent = Some(CODEX_PLAN_MAX_FIVE_HOUR_PERCENT);
        windowed[0].five_hour_resets_at = Some(1500);
        let route = step_of(route_planner(&windowed, &[]));
        assert_eq!(route.step, StepId::PlannerClaude);
        assert!(
            route.reason.contains("five-hour window"),
            "{}",
            route.reason
        );
        // The Claude cutoff still applies, and Codex takes over past it.
        let cutoff = [
            reading(AccountKind::CodexPlan, Some(10.0), Some(3000)),
            reading(
                AccountKind::ClaudePlan,
                Some(100.0 - CLAUDE_ACCOUNT_CUTOFF_PERCENT),
                Some(2000),
            ),
        ];
        assert_eq!(
            step_of(route_planner(&cutoff, &[])).step,
            StepId::PlannerCodexPlan
        );
        // Both unavailable: one rejection per step.
        let both = [
            reading(AccountKind::CodexPlan, Some(100.0), Some(2000)),
            reading(AccountKind::ClaudePlan, Some(100.0), Some(3000)),
        ];
        let RouteOutcome::Exhausted(rejections) = route_planner(&both, &[]) else {
            panic!("both plans are spent");
        };
        assert_eq!(
            rejections.iter().map(|r| r.step).collect::<Vec<_>>(),
            [StepId::PlannerCodexPlan, StepId::PlannerClaude]
        );
        // The Codex plan flag turns the step off.
        let RouteOutcome::Exhausted(rejections) = resolve_core(
            Role::Planner,
            Difficulty::Simple,
            &[reading(AccountKind::ClaudePlan, Some(100.0), Some(3000))],
            &[],
            ApiHeadroom::default(),
            1000,
            (
                StepId::configured,
                false,
                true,
                ProviderCounts::default(),
                false,
            ),
        ) else {
            panic!("Claude is spent and Codex is off");
        };
        assert!(rejections.iter().any(|r| r.step == StepId::PlannerCodexPlan
            && r.reason.contains("CODEX_PLAN_ROUTING_ENABLED")));
    }

    #[test]
    fn planner_chain_parses_and_maps_its_step() {
        assert_eq!(
            StepId::parse("planner-codex-plan"),
            Some(StepId::PlannerCodexPlan)
        );
        for step in PLANNER_STEPS {
            assert_eq!(StepId::parse(step.id.as_str()), Some(step.id));
            assert_eq!(step.id.account(), step.account);
            assert!(step.id.configured());
        }
        assert_eq!(StepId::PlannerCodexPlan.label(), "Codex plan allowance");
        assert_eq!(
            provider_group("codex", MODEL_GPT_6_3_ASTRA, Some(CODEX_ACCOUNT_KEY_PLAN)),
            Some(ProviderGroup::CodexPlan)
        );
    }

    #[test]
    fn every_role_model_and_effort_exists_in_the_catalog() {
        for step in IMPLEMENTER_STEPS
            .iter()
            .chain(REVIEWER_STEPS)
            .chain(PLANNER_STEPS)
        {
            let model = MODELS
                .iter()
                .chain(PARKED_MODELS)
                .find(|model| model.id == step.model)
                .unwrap_or_else(|| panic!("{} is not in MODELS", step.model));
            assert!(
                model.efforts.contains(&step.simple_effort),
                "{} does not accept {}",
                step.model,
                step.simple_effort
            );
            assert!(
                model.efforts.contains(&step.hard_effort),
                "{} does not accept {}",
                step.model,
                step.hard_effort
            );
        }
    }

    #[test]
    fn every_configured_chain_starts_at_its_first_step() {
        let chosen = resolve(
            Role::Implementer,
            Difficulty::Simple,
            &[],
            &[],
            ApiHeadroom::default(),
            1_000,
        );
        let RouteOutcome::Chosen(chosen) = chosen else {
            panic!("{chosen:?}")
        };
        assert_eq!(chosen.step, StepId::ImplementerCodexPlan);
        assert_eq!(chosen.model, MODEL_GPT_6_2_SOL);
        assert_eq!(chosen.effort, ROLE_IMPLEMENTER_CODEX_EFFORT);

        let chosen = resolve(
            Role::Implementer,
            Difficulty::Hard,
            &[],
            &[],
            ApiHeadroom::default(),
            1_000,
        );
        let RouteOutcome::Chosen(chosen) = chosen else {
            panic!("{chosen:?}")
        };
        assert_eq!(chosen.effort, ROLE_IMPLEMENTER_CODEX_EFFORT);

        let chosen = resolve(
            Role::Reviewer,
            Difficulty::Simple,
            &[],
            &[],
            ApiHeadroom::default(),
            1_000,
        );
        let RouteOutcome::Chosen(chosen) = chosen else {
            panic!("{chosen:?}")
        };
        assert_eq!(chosen.step, StepId::ReviewerOpenAiApi);
        assert_eq!(chosen.model, MODEL_GPT_6_LUNA);
        assert_eq!(chosen.effort, ROLE_REVIEWER_LUNA_EFFORT);
    }

    #[test]
    fn codex_implementer_effort_ignores_difficulty_but_sonnet_follows_it() {
        let now = 1_000;
        for (difficulty, sonnet_effort) in [
            (Difficulty::Simple, ROLE_IMPLEMENTER_SIMPLE_EFFORT),
            (Difficulty::Hard, ROLE_IMPLEMENTER_HARD_EFFORT),
        ] {
            let RouteOutcome::Chosen(codex) = resolve(
                Role::Implementer,
                difficulty,
                &[],
                &[],
                ApiHeadroom::default(),
                now,
            ) else {
                panic!()
            };
            assert_eq!(codex.step, StepId::ImplementerCodexPlan);
            assert_eq!(codex.effort, ROLE_IMPLEMENTER_CODEX_EFFORT);

            let RouteOutcome::Chosen(sonnet) = resolve_with(
                Role::Implementer,
                difficulty,
                &[],
                &[],
                ApiHeadroom::default(),
                now,
                (|step| matches!(step, StepId::ImplementerClaude), true, true),
            ) else {
                panic!()
            };
            assert_eq!(sonnet.step, StepId::ImplementerClaude);
            assert_eq!(sonnet.effort, sonnet_effort);
        }
        assert_eq!(ROLE_IMPLEMENTER_SIMPLE_EFFORT, "medium");
        assert_eq!(ROLE_IMPLEMENTER_HARD_EFFORT, "high");
    }

    #[test]
    fn sonnet_implementers_drain_claude_to_the_cutoff() {
        let now = 1_000_000;
        let configured = |step| matches!(step, StepId::ImplementerClaude);
        // No reserve: days to reset never matter, only the 2% cutoff.
        for (used, days, expected) in [
            (10.0, 6.0, Some(StepId::ImplementerClaude)),
            (97.9, 6.0, Some(StepId::ImplementerClaude)),
            (97.9, 0.1, Some(StepId::ImplementerClaude)),
            (98.5, 6.0, None),
        ] {
            let readings = [reading(
                AccountKind::ClaudePlan,
                Some(used),
                Some(now + (days * 86_400.0) as i64),
            )];
            let outcome = resolve_with(
                Role::Implementer,
                Difficulty::Simple,
                &readings,
                &[],
                ApiHeadroom::default(),
                now,
                (configured, true, true),
            );
            let chosen = match outcome {
                RouteOutcome::Chosen(chosen) => Some(chosen.step),
                RouteOutcome::Exhausted(_) => None,
            };
            assert_eq!(chosen, expected, "{used}% used, {days} days left");
        }
    }

    #[test]
    fn implementers_break_unknown_reset_ties_with_codex_and_never_use_credits() {
        let now = 1_000_000;
        let reset = now + 86_400;
        let routed = |readings: &[AccountReading]| {
            let RouteOutcome::Chosen(chosen) = resolve_with(
                Role::Implementer,
                Difficulty::Hard,
                readings,
                &[],
                ApiHeadroom::default(),
                now,
                (all_configured, true, true),
            ) else {
                panic!()
            };
            chosen.step
        };
        assert_eq!(
            routed(&[reading(AccountKind::CodexPlan, Some(99.0), Some(reset))]),
            StepId::ImplementerCodexPlan
        );
        // With the Codex plan allowance exhausted, an implementer goes to Sonnet on Claude.
        let sonnet = routed(&[
            reading(AccountKind::CodexPlan, Some(100.0), Some(reset)),
            reading(AccountKind::ClaudePlan, Some(10.0), Some(reset)),
        ]);
        assert_eq!(sonnet, StepId::ImplementerClaude);
        let RouteOutcome::Exhausted(rejections) = resolve_with(
            Role::Implementer,
            Difficulty::Hard,
            &[
                reading(AccountKind::CodexPlan, Some(100.0), Some(reset)),
                reading(AccountKind::ClaudePlan, Some(100.0), Some(reset)),
            ],
            &[],
            ApiHeadroom::default(),
            now,
            (all_configured, true, true),
        ) else {
            panic!()
        };
        assert_eq!(
            rejections.iter().map(|r| r.step).collect::<Vec<_>>(),
            vec![StepId::ImplementerCodexPlan, StepId::ImplementerClaude]
        );
        assert!(IMPLEMENTER_STEPS.iter().all(|step| {
            step.id != StepId::ImplementerCodexCredits && step.id != StepId::ImplementerDeepSeek
        }));
        assert_eq!(
            StepId::parse("implementer-codex-credits"),
            Some(StepId::ImplementerCodexCredits)
        );
    }

    #[test]
    fn fireworks_billing_text_counts_as_exhaustion_but_a_windowed_limit_does_not() {
        for text in [
            "402 Payment Required: your Fireworks credits are exhausted",
            "Account is suspended: monthly spend limit reached",
            "You have reached your spending limit",
        ] {
            assert!(is_provider_exhaustion(text), "{text}");
        }
        assert!(!is_provider_exhaustion(
            "429 rate limit: 600 requests per minute spend limit"
        ));
    }

    /// The one test that pins the reviewer order. To reorder, edit `REVIEWER_STEPS` and this list.
    #[test]
    fn reviewer_steps_keep_the_intended_order() {
        assert_eq!(
            REVIEWER_STEPS
                .iter()
                .map(|step| step.id)
                .collect::<Vec<_>>(),
            [
                StepId::ReviewerOpenAiApi,
                StepId::ReviewerClaudeApi,
                StepId::ReviewerCodexPlan,
                StepId::ReviewerDeepSeek,
                StepId::ReviewerFireworks,
                StepId::ReviewerClaudePlan,
            ]
        );
    }

    #[test]
    fn reviewer_step_identities_models_and_implementer_exclusions() {
        for (text, step) in [
            ("reviewer-claude-plan", StepId::ReviewerClaudePlan),
            ("reviewer-codex-plan", StepId::ReviewerCodexPlan),
            ("reviewer-deepseek", StepId::ReviewerDeepSeek),
            ("reviewer-fireworks", StepId::ReviewerFireworks),
        ] {
            assert_eq!(StepId::parse(text), Some(step));
            assert_eq!(step.as_str(), text);
        }
        assert!(StepId::ReviewerCodexPlan.configured());
        assert!(!step_parked(StepId::ReviewerCodexPlan), "Luna is offered");
        assert!(!step_parked(StepId::ImplementerCodexPlan), "Sol is offered");
        assert!(
            !step_parked(StepId::PlannerCodexPlan),
            "Astra 6.3 is offered"
        );
        assert!(StepId::ReviewerDeepSeek.configured());
        assert!(StepId::ReviewerFireworks.configured());
        let step = |id| REVIEWER_STEPS.iter().find(|step| step.id == id).unwrap();
        let deepseek = step(StepId::ReviewerDeepSeek);
        assert_eq!(deepseek.model, MODEL_DEEPSEEK_V41_FLASH);
        assert_eq!(deepseek.hard_effort, ROLE_REVIEWER_DEEPSEEK_EFFORT);
        assert_eq!(deepseek.account, AccountKind::DeepSeek);
        let fireworks = step(StepId::ReviewerFireworks);
        assert_eq!(fireworks.model, MODEL_DEEPSEEK_V41_FLASH_FIREWORKS);
        assert_eq!(
            fireworks.hard_effort,
            ROLE_REVIEWER_DEEPSEEK_FIREWORKS_EFFORT
        );
        assert_eq!(fireworks.account, AccountKind::Fireworks);
        assert!(IMPLEMENTER_STEPS.iter().all(|step| {
            step.account != AccountKind::DeepSeek
                && step.account != AccountKind::Fireworks
                && step.model != MODEL_GPT_6_LUNA
        }));
    }

    fn mark(step: StepId, now: i64) -> ExhaustedStep {
        ExhaustedStep {
            step,
            until: now + 100,
        }
    }

    /// Marks for every reviewer step before `step` in `REVIEWER_STEPS`.
    fn marks_before(step: StepId, now: i64) -> Vec<ExhaustedStep> {
        REVIEWER_STEPS
            .iter()
            .take_while(|candidate| candidate.id != step)
            .map(|candidate| mark(candidate.id, now))
            .collect()
    }

    /// The reviewer step right after `step` in `REVIEWER_STEPS`.
    fn step_after(step: StepId) -> StepId {
        let position = REVIEWER_STEPS.iter().position(|s| s.id == step).unwrap();
        REVIEWER_STEPS[position + 1].id
    }

    fn route_reviewer(
        readings: &[AccountReading],
        marks: &[ExhaustedStep],
        codex_enabled: bool,
        now: i64,
    ) -> RouteOutcome {
        resolve_with(
            Role::Reviewer,
            Difficulty::Simple,
            readings,
            marks,
            ApiHeadroom::default(),
            now,
            (all_configured, codex_enabled, true),
        )
    }

    #[test]
    fn each_reviewer_step_takes_over_when_the_steps_before_it_are_exhausted() {
        let now = 1000;
        for (index, step) in REVIEWER_STEPS.iter().enumerate() {
            let RouteOutcome::Chosen(route) =
                route_reviewer(&[], &marks_before(step.id, now), true, now)
            else {
                panic!("{:?} should take over", step.id);
            };
            assert_eq!(route.step, step.id, "step {index}");
            assert_eq!(route.model, step.model);
            assert_eq!(route.effort, step.hard_effort);
            assert_eq!(route.account, step.account);
        }
        let all: Vec<_> = REVIEWER_STEPS.iter().map(|s| mark(s.id, now)).collect();
        let RouteOutcome::Exhausted(rejections) = route_reviewer(&[], &all, true, now) else {
            panic!("nothing is left");
        };
        assert_eq!(rejections.len(), REVIEWER_STEPS.len());
    }

    #[test]
    fn a_fireworks_mark_never_blocks_deepinfra_and_a_deepinfra_mark_sends_work_on() {
        let now = 1000;
        let mut marks = marks_before(StepId::ReviewerDeepSeek, now);
        marks.push(mark(StepId::ReviewerFireworks, now));
        let RouteOutcome::Chosen(route) = route_reviewer(&[], &marks, true, now) else {
            panic!()
        };
        assert_eq!(route.step, StepId::ReviewerDeepSeek);
        let mut marks = marks_before(StepId::ReviewerDeepSeek, now);
        marks.push(mark(StepId::ReviewerDeepSeek, now));
        let RouteOutcome::Chosen(route) = route_reviewer(&[], &marks, true, now) else {
            panic!()
        };
        assert_eq!(route.step, step_after(StepId::ReviewerDeepSeek));
    }

    #[test]
    fn the_codex_plan_reviewer_has_no_reviewer_ceiling_and_obeys_its_flag() {
        let now = 1000;
        let marks = marks_before(StepId::ReviewerCodexPlan, now);
        let at = |used: f64, codex: bool| {
            let readings = [
                reading(AccountKind::CodexPlan, Some(used), Some(now + 100)),
                reading(AccountKind::ClaudePlan, Some(10.0), Some(now + 100)),
            ];
            let RouteOutcome::Chosen(route) = route_reviewer(&readings, &marks, codex, now) else {
                panic!()
            };
            route
        };
        for used in [10.0, 80.0, 99.9] {
            let route = at(used, true);
            assert_eq!(route.step, StepId::ReviewerCodexPlan, "{used}");
            assert_eq!(route.model, MODEL_GPT_6_LUNA);
            assert_eq!(route.effort, ROLE_REVIEWER_LUNA_EFFORT);
        }
        assert_eq!(at(100.0, true).step, step_after(StepId::ReviewerCodexPlan));
        let off = at(10.0, false);
        assert_eq!(off.step, step_after(StepId::ReviewerCodexPlan));
        assert!(
            off.reason
                .contains("disabled by CODEX_PLAN_ROUTING_ENABLED")
        );
        // The shipped flag turns the step on: the ChatGPT Plus plan is for Luna reviews.
        const { assert!(CODEX_PLAN_ROUTING_ENABLED) };
    }

    #[test]
    fn search_walks_the_reviewer_steps_without_the_deepseek_ones() {
        let expected: Vec<_> = REVIEWER_STEPS
            .iter()
            .map(|step| step.id)
            .filter(|id| !matches!(id, StepId::ReviewerDeepSeek | StepId::ReviewerFireworks))
            .collect();
        assert_eq!(
            search_steps().map(|step| step.id).collect::<Vec<_>>(),
            expected
        );
        assert!(expected.contains(&StepId::ReviewerOpenAiApi));
        assert!(expected.contains(&StepId::ReviewerClaudeApi));
        assert!(expected.contains(&StepId::ReviewerCodexPlan));
        assert!(expected.contains(&StepId::ReviewerClaudePlan));
    }

    #[test]
    fn search_gates_apply_flags_marks_and_the_codex_windows_but_no_chat_caps() {
        let now = 1000;
        let on = (true, true);
        let gate = |id, readings: &[AccountReading], exhausted: &[ExhaustedStep], flags| {
            search_step_gate(id, readings, exhausted, now, flags)
        };
        for id in [
            StepId::ReviewerOpenAiApi,
            StepId::ReviewerClaudeApi,
            StepId::ReviewerCodexPlan,
            StepId::ReviewerClaudePlan,
        ] {
            assert_eq!(gate(id, &[], &[], on), Ok(()), "{id:?}");
            let mark = ExhaustedStep {
                step: id,
                until: now + 5,
            };
            assert!(
                gate(id, &[], &[mark], on)
                    .unwrap_err()
                    .contains("exhausted")
            );
            let expired = ExhaustedStep {
                step: id,
                until: now,
            };
            assert_eq!(gate(id, &[], &[expired], on), Ok(()));
        }
        assert!(
            gate(StepId::ReviewerOpenAiApi, &[], &[], (true, false))
                .unwrap_err()
                .contains("OPENAI_API_ROUTING_ENABLED")
        );
        assert!(
            gate(StepId::ReviewerCodexPlan, &[], &[], (false, true))
                .unwrap_err()
                .contains("CODEX_PLAN_ROUTING_ENABLED")
        );
        let full = AccountReading {
            five_hour_used_percent: Some(CODEX_PLAN_MAX_FIVE_HOUR_PERCENT),
            five_hour_resets_at: Some(now + 60),
            ..reading(AccountKind::CodexPlan, Some(10.0), Some(now + 100))
        };
        assert!(
            gate(
                StepId::ReviewerCodexPlan,
                std::slice::from_ref(&full),
                &[],
                on
            )
            .unwrap_err()
            .contains("five-hour")
        );
        let unknown_reset = AccountReading {
            five_hour_resets_at: None,
            ..full
        };
        assert_eq!(
            gate(StepId::ReviewerCodexPlan, &[unknown_reset], &[], on),
            Ok(())
        );
    }

    #[test]
    fn the_codex_plan_reviewer_skips_a_full_five_hour_window_until_it_resets() {
        let now = 1000;
        let marks = marks_before(StepId::ReviewerCodexPlan, now);
        let at = |used: Option<f64>, reset: Option<i64>| {
            let readings = [
                AccountReading {
                    five_hour_used_percent: used,
                    five_hour_resets_at: reset,
                    ..reading(AccountKind::CodexPlan, Some(10.0), Some(now + 100))
                },
                reading(AccountKind::ClaudePlan, Some(10.0), Some(now + 100)),
            ];
            let RouteOutcome::Chosen(route) = route_reviewer(&readings, &marks, true, now) else {
                panic!()
            };
            route
        };
        let full = CODEX_PLAN_MAX_FIVE_HOUR_PERCENT;
        for (used, reset) in [
            (None, None),
            (Some(full - 0.1), Some(now + 60)),
            (Some(100.0), Some(now)),
            (Some(100.0), None),
        ] {
            assert_eq!(
                at(used, reset).step,
                StepId::ReviewerCodexPlan,
                "{used:?} {reset:?}"
            );
        }
        for used in [full, 100.0] {
            let route = at(Some(used), Some(now + 60));
            assert_eq!(route.step, step_after(StepId::ReviewerCodexPlan), "{used}");
            assert!(
                route.reason.contains("five-hour window"),
                "{}",
                route.reason
            );
        }
    }

    #[test]
    fn the_claude_plan_reviewer_stops_at_its_ceiling_but_implementers_do_not() {
        let now = 1000;
        let marks = marks_before(StepId::ReviewerClaudePlan, now);
        let claude_at = |used: f64| {
            let readings = [reading(
                AccountKind::ClaudePlan,
                Some(used),
                Some(now + 100),
            )];
            route_reviewer(&readings, &marks, true, now)
        };
        for used in [0.0, ROLE_REVIEWER_CLAUDE_PLAN_MAX_WEEKLY_PERCENT - 0.1] {
            let RouteOutcome::Chosen(route) = claude_at(used) else {
                panic!("{used}")
            };
            assert_eq!(route.step, StepId::ReviewerClaudePlan);
            assert_eq!(route.model, MODEL_HAIKU);
            assert_eq!(route.effort, ROLE_REVIEWER_HAIKU_EFFORT);
        }
        let RouteOutcome::Exhausted(rejections) =
            claude_at(ROLE_REVIEWER_CLAUDE_PLAN_MAX_WEEKLY_PERCENT)
        else {
            panic!()
        };
        assert_eq!(rejections.len(), REVIEWER_STEPS.len());
        let plan = rejections
            .iter()
            .find(|r| r.step == StepId::ReviewerClaudePlan)
            .unwrap();
        assert!(
            plan.reason.contains("80% a plan reviewer may use"),
            "{}",
            plan.reason
        );
        let readings = [reading(
            AccountKind::ClaudePlan,
            Some(85.0),
            Some(now + 100),
        )];
        let RouteOutcome::Chosen(route) = resolve_with(
            Role::Implementer,
            Difficulty::Simple,
            &readings,
            &[mark(StepId::ImplementerCodexPlan, now)],
            ApiHeadroom::default(),
            now,
            (StepId::configured, true, true),
        ) else {
            panic!()
        };
        assert_eq!(route.step, StepId::ImplementerClaude);
    }

    #[test]
    fn full_provider_groups_skip_their_reviewer_step_with_a_cap_reason() {
        let now = 1000;
        let mut counts = ProviderCounts {
            enabled_plan: [true; 2],
            enabled_api: [true; 2],
            ..Default::default()
        };
        counts.open[ProviderGroup::DsfApi as usize] = MAX_OPEN_DSF_API_AGENTS;
        let marks = marks_before(StepId::ReviewerDeepSeek, now);
        let RouteOutcome::Chosen(route) = resolve_with_groups(
            Role::Reviewer,
            Difficulty::Simple,
            &[],
            &marks,
            ApiHeadroom::default(),
            now,
            counts,
        ) else {
            panic!()
        };
        assert_eq!(route.step, step_after(StepId::ReviewerDeepSeek));
        for group in [ProviderGroup::ClaudePlanA, ProviderGroup::ClaudePlanB] {
            counts.open[group as usize] = group.cap();
        }
        counts.open[ProviderGroup::DsfFireworks as usize] = MAX_OPEN_DSF_FIREWORKS_AGENTS;
        let all: Vec<_> = REVIEWER_STEPS
            .iter()
            .filter(|s| {
                !matches!(
                    s.account,
                    AccountKind::DeepSeek | AccountKind::Fireworks | AccountKind::ClaudePlan
                )
            })
            .map(|s| mark(s.id, now))
            .collect();
        let RouteOutcome::Exhausted(rejections) = resolve_with_groups(
            Role::Reviewer,
            Difficulty::Simple,
            &[],
            &all,
            ApiHeadroom::default(),
            now,
            counts,
        ) else {
            panic!()
        };
        assert_eq!(rejections.len(), REVIEWER_STEPS.len());
        for step in [
            StepId::ReviewerDeepSeek,
            StepId::ReviewerFireworks,
            StepId::ReviewerClaudePlan,
        ] {
            let rejection = rejections.iter().find(|r| r.step == step).unwrap();
            assert!(is_cap_reason(&rejection.reason), "{step:?}");
        }
    }

    #[test]
    fn haiku_reviewer_effort_is_xhigh() {
        assert_eq!(ROLE_REVIEWER_HAIKU_EFFORT, "xhigh");
    }

    #[test]
    fn reviewers_start_at_luna_on_the_api() {
        let now = 1000;
        let RouteOutcome::Chosen(chosen) = resolve_with(
            Role::Reviewer,
            Difficulty::Simple,
            &[],
            &[],
            ApiHeadroom::default(),
            now,
            (all_configured, true, true),
        ) else {
            panic!()
        };
        assert_eq!(chosen.step, StepId::ReviewerOpenAiApi);
        assert_eq!(chosen.account, AccountKind::OpenAiApi);
        assert_eq!(chosen.model, MODEL_GPT_6_LUNA);
        assert_eq!(chosen.effort, ROLE_REVIEWER_LUNA_EFFORT);
    }

    #[test]
    fn exhausted_marks_skip_until_their_reset_and_past_marks_are_ignored() {
        let now = 1_000_000;
        let configured = |step| matches!(step, StepId::ImplementerClaude);
        let marks = [ExhaustedStep {
            step: StepId::ImplementerClaude,
            until: now + 10,
        }];
        let RouteOutcome::Exhausted(rejections) = resolve_with(
            Role::Implementer,
            Difficulty::Simple,
            &[],
            &marks,
            ApiHeadroom::default(),
            now,
            (configured, true, true),
        ) else {
            panic!()
        };
        assert!(rejections.iter().any(|rejection| {
            rejection.step == StepId::ImplementerClaude
                && rejection.reason.contains("marked exhausted")
        }));

        let marks = [ExhaustedStep {
            step: StepId::ImplementerClaude,
            until: now - 1,
        }];
        let RouteOutcome::Chosen(chosen) = resolve_with(
            Role::Implementer,
            Difficulty::Simple,
            &[],
            &marks,
            ApiHeadroom::default(),
            now,
            (configured, true, true),
        ) else {
            panic!()
        };
        assert_eq!(chosen.step, StepId::ImplementerClaude);

        let marks = [
            ExhaustedStep {
                step: StepId::ImplementerCodexPlan,
                until: now + 10,
            },
            ExhaustedStep {
                step: StepId::ImplementerClaude,
                until: now + 10,
            },
        ];
        let RouteOutcome::Exhausted(rejections) = resolve(
            Role::Implementer,
            Difficulty::Simple,
            &[],
            &marks,
            ApiHeadroom::default(),
            now,
        ) else {
            panic!()
        };
        assert!(rejections.iter().any(|rejection| {
            rejection.step == StepId::ImplementerClaude
                && rejection.reason.contains("marked exhausted")
        }));
    }

    #[test]
    fn reviewer_headroom_falls_back_to_haiku() {
        let budget = (OPENAI_API_TPM_LIMIT as f64 * OPENAI_API_TPM_BUDGET) as u64;
        for (tokens, projected, active, expected) in [
            (budget - 1, 0, 0, StepId::ReviewerOpenAiApi),
            (budget, 0, 0, StepId::ReviewerClaudeApi),
            (budget - 1, 1, 0, StepId::ReviewerClaudeApi),
            (
                0,
                0,
                OPENAI_API_MAX_ACTIVE_REVIEWERS - 1,
                StepId::ReviewerOpenAiApi,
            ),
            (
                0,
                0,
                OPENAI_API_MAX_ACTIVE_REVIEWERS,
                StepId::ReviewerClaudeApi,
            ),
        ] {
            // The Codex plan step goes first; take it out so the API headroom decides.
            let RouteOutcome::Chosen(route) = resolve(
                Role::Reviewer,
                Difficulty::Simple,
                &[],
                &[mark(StepId::ReviewerCodexPlan, 1000)],
                ApiHeadroom {
                    recent_tokens: tokens,
                    projected_tokens: projected,
                    active_reviewers: active,
                },
                1000,
            ) else {
                panic!()
            };
            assert_eq!(route.step, expected);
            if expected == StepId::ReviewerClaudeApi {
                assert_eq!(route.model, MODEL_HAIKU);
                assert_eq!(route.effort, ROLE_REVIEWER_HAIKU_EFFORT);
                assert_eq!(route.account, AccountKind::ClaudeApi);
                assert!(route.reason.contains("fall back to Haiku"));
            }
        }
    }

    #[test]
    fn api_tpm_classifier_accepts_the_provider_error_and_excludes_other_limits() {
        assert!(is_api_tpm_rate_limit(
            "Rate limit reached for gpt-6-luna in organization org-example on tokens per min (TPM): Limit 2000000, Used 1800000, Requested 240000. Please try again in 1.2s."
        ));
        for text in [
            "Rate limit reached on requests per min (RPM)",
            "429 Too Many Requests",
            "insufficient_quota",
            "Review the tokens per min (TPM) configuration",
        ] {
            assert!(!is_api_tpm_rate_limit(text), "{text}");
        }
    }

    #[test]
    fn provider_exhaustion_matches_billing_phrases_and_never_a_windowed_limit() {
        for text in [
            "You exceeded your current quota, please check your plan and billing details",
            "insufficient_quota",
            "402 Payment Required",
            "Pi stopped this turn with an error: 402 status code (no body)",
            "The credit balance is too low",
            "Claude reported an error: Your credit balance is too low to access the Anthropic API.",
            "Insufficient Balance",
            "Monthly quota exhausted for this organization",
        ] {
            assert!(is_provider_exhaustion(text), "{text}");
        }
        for text in [
            "429 Too Many Requests",
            "rate limit reached for requests",
            "Requests per minute quota reached, retry in 20 seconds",
            "Quota exceeded for requests per minute",
            "This request would exceed your organization's rate limit of 50,000 input tokens per minute",
            "Rate limit reached for gpt-6-luna on tokens per min (TPM): Limit 200000",
            "The project quota is shown in the console",
            "Overloaded",
        ] {
            assert!(!is_provider_exhaustion(text), "{text}");
        }
    }

    #[test]
    fn api_reset_uses_each_providers_configured_utc_credit_day() {
        assert_eq!(crate::OPENAI_API_CREDIT_RESET_DAY, 1);
        assert_eq!(crate::ANTHROPIC_API_CREDIT_RESET_DAY_A, 27);
        assert_eq!(crate::ANTHROPIC_API_CREDIT_RESET_DAY_B, 7);
        let a = crate::CLAUDE_ACCOUNT_KEY_API_A;
        let claude_day = crate::ANTHROPIC_API_CREDIT_RESET_DAY_A;
        assert_eq!(
            claude_api_reset_at(a, days_from_civil(2026, 12, 1) * 86_400),
            days_from_civil(2026, 12, claude_day) * 86_400
        );
        assert_eq!(
            claude_api_reset_at(a, days_from_civil(2026, 12, claude_day) * 86_400),
            days_from_civil(2027, 1, claude_day) * 86_400
        );
        assert_eq!(
            claude_api_reset_at(a, days_from_civil(2026, 12, 31) * 86_400),
            days_from_civil(2027, 1, claude_day) * 86_400
        );
        let b = crate::CLAUDE_ACCOUNT_KEY_API_B;
        assert_eq!(
            claude_api_reset_at(b, days_from_civil(2026, 12, 1) * 86_400),
            days_from_civil(2026, 12, 7) * 86_400
        );
        assert_eq!(
            claude_api_reset_at(b, days_from_civil(2026, 12, 27) * 86_400),
            days_from_civil(2027, 1, 7) * 86_400
        );
        assert_eq!(claude_api_reset_day("legacy-role-mark"), claude_day);
        let noon = 12 * 3_600;
        let late_november = days_from_civil(2026, 11, 29) * 86_400 + noon;
        assert_eq!(
            openai_api_reset_at(late_november),
            days_from_civil(2026, 12, 1) * 86_400
        );
        let on_reset_day = days_from_civil(2026, 12, 1) * 86_400;
        assert_eq!(
            openai_api_reset_at(on_reset_day),
            days_from_civil(2027, 1, 1) * 86_400
        );
        let year_end = days_from_civil(2026, 12, 31) * 86_400 + noon;
        assert_eq!(
            openai_api_reset_at(year_end),
            days_from_civil(2027, 1, 1) * 86_400
        );
    }
}

#[cfg(test)]
mod claude_limit_tests {
    use super::*;
    #[test]
    fn claude_usage_limit_errors_are_recognized() {
        assert!(is_claude_usage_limit(
            "Claude reported an error: You've hit your limit. Resets Nov 10."
        ));
        assert!(!is_claude_usage_limit(
            "Claude reported an error: server overloaded"
        ));
        assert!(!is_claude_usage_limit(
            "Claude reported an error: context limit reached"
        ));
        assert!(!is_claude_usage_limit(
            "Claude reported an error: rate limit reached for requests"
        ));
    }
}

#[cfg(test)]
mod claude_limit_window_tests {
    use super::*;
    #[test]
    fn claude_limit_messages_name_their_window_only_when_they_do() {
        for text in [
            "Claude reported an error: 5-hour limit reached. Resets 7pm.",
            "Claude reported an error: 5-hour usage limit reached.",
            "Claude reported an error: Five-hour usage limit reached.",
            "Claude reported an error: You have hit your session limit.",
            "Claude reported an error: 5 hours limit reached.",
            "Claude reported an error: 5-hour limit reached. Quota exceeded for this window.",
        ] {
            assert_eq!(
                claude_limit_window(text),
                ClaudeLimitWindow::FiveHour,
                "{text}"
            );
        }
        for text in [
            "Claude reported an error: Weekly limit reached. Resets Nov 10.",
            "Claude reported an error: You have hit your 7-day usage limit.",
            "Claude reported an error: You've hit your 7-day limit.",
            "Claude reported an error: You've reached your weekly allowance.",
        ] {
            assert_eq!(
                claude_limit_window(text),
                ClaudeLimitWindow::Weekly,
                "{text}"
            );
        }
        for text in [
            "Claude reported an error: You've hit your limit. Resets Nov 10.",
            "Claude reported an error: 5-hour limit and weekly limit both differ",
            "Claude reported an error: weekly session limit reached",
            "Claude reported an error: limit resets in 15 hours",
            "Claude reported an error: limit resets in 25 hour",
            "Claude reported an error: your limit resets in 17 days",
            "Claude reported an error: unsupported 15-hour batch",
            "Claude reported an error: biweekly report failed",
            "Overloaded. Weekly maintenance window in effect, retry later.",
            "You've hit your limit. Resets 7pm. Weekly usage 60%.",
            "Claude reported an error: session expired, log in again",
        ] {
            assert_eq!(
                claude_limit_window(text),
                ClaudeLimitWindow::Unknown,
                "{text}"
            );
        }
    }
}

#[cfg(test)]
mod provider_cap_tests {
    use super::tests::resolve_with_groups;
    use super::*;

    #[test]
    fn provider_caps_mapping_matches_every_route_and_distinguishes_accounts() {
        for role in [Role::Implementer, Role::Reviewer, Role::Planner] {
            for step in steps(role) {
                let (agent, key) = match step.account {
                    AccountKind::CodexPlan => ("codex", Some(CODEX_ACCOUNT_KEY_PLAN)),
                    AccountKind::OpenAiApi => ("codex", Some(CODEX_ACCOUNT_KEY_API)),
                    AccountKind::ClaudePlan => ("claude", Some(CLAUDE_ACCOUNT_KEY_PLAN_B)),
                    AccountKind::ClaudeApi => ("claude", Some(CLAUDE_ACCOUNT_KEY_API_B)),
                    AccountKind::DeepSeek | AccountKind::Fireworks => ("pi", None),
                };
                assert_eq!(
                    provider_group(agent, step.model, key).unwrap().account(),
                    step.account
                );
            }
        }
        for (agent, model, key, expected) in [
            (
                "codex",
                MODEL_GPT_6_2_SOL,
                None,
                Some(ProviderGroup::CodexPlan),
            ),
            ("claude", MODEL_OPUS, None, Some(ProviderGroup::ClaudePlanA)),
            (
                "claude",
                MODEL_OPUS,
                Some(CLAUDE_ACCOUNT_KEY_PLAN_B),
                Some(ProviderGroup::ClaudePlanB),
            ),
            (
                "claude",
                MODEL_HAIKU,
                Some(CLAUDE_ACCOUNT_KEY_API_A),
                Some(ProviderGroup::HaikuApiA),
            ),
            (
                "claude",
                MODEL_HAIKU,
                Some(CLAUDE_ACCOUNT_KEY_API_B),
                Some(ProviderGroup::HaikuApiB),
            ),
            (
                "pi",
                MODEL_DEEPSEEK_V41_FLASH_FIREWORKS,
                None,
                Some(ProviderGroup::DsfFireworks),
            ),
            ("pi", "another-model", None, None),
            (
                "codex",
                MODEL_GPT_6_2_SOL,
                Some(CODEX_ACCOUNT_KEY_API),
                None,
            ),
            ("claude", MODEL_OPUS, Some(CLAUDE_ACCOUNT_KEY_API_A), None),
        ] {
            assert_eq!(provider_group(agent, model, key), expected);
        }
    }

    #[test]
    fn provider_caps_fall_through_and_report_every_full_account() {
        let mut counts = ProviderCounts {
            enabled_plan: [true; 2],
            enabled_api: [true; 2],
            ..Default::default()
        };
        for (group, role, expected) in [
            (
                ProviderGroup::CodexPlan,
                Role::Implementer,
                Some(StepId::ImplementerClaude),
            ),
            (
                ProviderGroup::ClaudePlanA,
                Role::Implementer,
                Some(StepId::ImplementerClaude),
            ),
            (ProviderGroup::ClaudePlanB, Role::Implementer, None),
            (
                ProviderGroup::LunaApi,
                Role::Reviewer,
                Some(StepId::ReviewerClaudeApi),
            ),
            (
                ProviderGroup::HaikuApiA,
                Role::Reviewer,
                Some(StepId::ReviewerClaudeApi),
            ),
            (
                ProviderGroup::HaikuApiB,
                Role::Reviewer,
                Some(StepId::ReviewerDeepSeek),
            ),
        ] {
            counts.open[group as usize] = group.cap();
            let outcome = resolve_with_groups(
                role,
                Difficulty::Simple,
                &[],
                &[],
                ApiHeadroom::default(),
                1,
                counts,
            );
            match (outcome, expected) {
                (RouteOutcome::Chosen(route), Some(step)) => assert_eq!(route.step, step),
                (RouteOutcome::Exhausted(rejections), None) => {
                    if group == ProviderGroup::HaikuApiB {
                        let reasons = rejections
                            .iter()
                            .map(|r| r.reason.as_str())
                            .collect::<Vec<_>>()
                            .join(" ");
                        assert!(reasons.contains("Haiku API account A"));
                        assert!(reasons.contains("Haiku API account B"));
                        assert!(!reasons.contains("marked exhausted"));
                    }
                }
                other => panic!("{group:?}: {other:?}"),
            }
        }
        for group in ProviderGroup::ALL {
            counts.open[group as usize] = group.cap();
        }
        for role in [Role::Implementer, Role::Reviewer, Role::Planner] {
            let RouteOutcome::Exhausted(reasons) = resolve_with_groups(
                role,
                Difficulty::Simple,
                &[],
                &[],
                ApiHeadroom::default(),
                1,
                counts,
            ) else {
                panic!()
            };
            assert_eq!(reasons.len(), steps(role).len());
            assert!(
                reasons.iter().all(|reason| {
                    is_cap_reason(&reason.reason)
                        || reason.reason.contains("is disabled by")
                        || reason.reason.contains("not configured yet")
                }),
                "{role:?} {reasons:?}"
            );
            assert!(
                reasons
                    .iter()
                    .all(|reason| !reason.reason.contains(CAP_ADVICE)),
                "the advice is added once to the final error, not to each step"
            );
        }
    }

    #[test]
    fn luna_api_allows_four_reviewers_and_haiku_api_stays_at_three() {
        assert_eq!(MAX_OPEN_REVIEWERS_PER_PROVIDER, 4);
        assert_eq!(ProviderGroup::LunaApi.cap(), 4);
        let luna = ProviderGroup::LunaApi as usize;
        let mut counts = ProviderCounts::default();
        for open in 0..4 {
            counts.open[luna] = open;
            counts.reviewers[luna] = open;
            assert!(counts.rejection(ProviderGroup::LunaApi).is_none());
            assert!(counts.reviewer_rejection(ProviderGroup::LunaApi).is_none());
        }
        counts.open[luna] = 4;
        counts.reviewers[luna] = 4;
        assert!(counts.rejection(ProviderGroup::LunaApi).is_some());
        for group in [ProviderGroup::HaikuApiA, ProviderGroup::HaikuApiB] {
            let index = group as usize;
            counts.open[index] = 2;
            counts.reviewers[index] = 2;
            assert!(counts.rejection(group).is_none());
            counts.open[index] = 3;
            counts.reviewers[index] = 3;
            assert!(
                counts.rejection(group).is_some(),
                "a third Haiku reviewer fills the account, so a fourth cannot start"
            );
        }
    }

    #[test]
    fn a_fifth_luna_reviewer_falls_through_to_haiku() {
        let luna = ProviderGroup::LunaApi as usize;
        for (open, expected) in [
            (3, StepId::ReviewerOpenAiApi),
            (4, StepId::ReviewerClaudeApi),
        ] {
            let mut counts = ProviderCounts {
                enabled_plan: [true; 2],
                enabled_api: [true; 2],
                ..Default::default()
            };
            counts.open[luna] = open;
            counts.reviewers[luna] = open;
            let headroom = ApiHeadroom {
                active_reviewers: open,
                ..Default::default()
            };
            // Take the Codex plan out so the Luna API cap decides.
            let RouteOutcome::Chosen(route) = resolve_with_groups(
                Role::Reviewer,
                Difficulty::Simple,
                &[],
                &[ExhaustedStep {
                    step: StepId::ReviewerCodexPlan,
                    until: i64::MAX,
                }],
                headroom,
                1,
                counts,
            ) else {
                panic!()
            };
            assert_eq!(route.step, expected);
        }
    }

    #[test]
    fn provider_caps_reviewers_are_separate_per_account_and_do_not_limit_implementers() {
        let mut counts = ProviderCounts {
            enabled_plan: [true; 2],
            enabled_api: [true; 2],
            ..Default::default()
        };
        for group in ProviderGroup::ALL {
            counts.reviewers[group as usize] = MAX_OPEN_REVIEWERS_PER_PROVIDER;
            assert!(
                counts
                    .reviewer_rejection(group)
                    .unwrap()
                    .contains("reviewers open")
            );
        }
        assert!(matches!(
            resolve_with_groups(
                Role::Reviewer,
                Difficulty::Simple,
                &[],
                &[],
                ApiHeadroom::default(),
                1,
                counts
            ),
            RouteOutcome::Exhausted(_)
        ));
        let RouteOutcome::Chosen(route) = resolve_with_groups(
            Role::Implementer,
            Difficulty::Simple,
            &[],
            &[],
            ApiHeadroom::default(),
            1,
            counts,
        ) else {
            panic!()
        };
        assert_eq!(route.step, StepId::ImplementerCodexPlan);
        counts.reviewers[ProviderGroup::HaikuApiB as usize] = 0;
        let RouteOutcome::Chosen(route) = resolve_with_groups(
            Role::Reviewer,
            Difficulty::Simple,
            &[],
            &[],
            ApiHeadroom::default(),
            1,
            counts,
        ) else {
            panic!()
        };
        assert_eq!(route.step, StepId::ReviewerClaudeApi);
    }
}
