//! Role routing inputs and spawn helpers for role-based subagents (ADR 0043).
pub use crate::claude_account::EnabledAccounts;
use boblm_protocol::client::SessionInfo;
use boblm_store::{Session, Store};
use boblm_tuning::{
    AccountKind, AccountReading, ChosenRoute, Difficulty, Role, RouteOutcome, StepId,
};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// How the receiver of a boblm-delivered message should answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplyTrailer {
    Peer,
    Subagent,
    SubagentReport,
}

impl ReplyTrailer {
    pub fn text(self) -> &'static str {
        match self {
            Self::Peer => {
                "Reply to this message with reply_to_sender if a reply is needed. Text in your own chat is not seen by the sender."
            }
            Self::Subagent => {
                "Your final reply reaches your parent automatically when you finish, so do not send results back with message_parent. Use message_parent only for questions you need answered mid-task, and use ask for owner decisions."
            }
            Self::SubagentReport => {
                "No reply is needed to this report. Reuse the subagent with ping_peer if you need more work, or archive it when done."
            }
        }
    }
}

/// Append the stable reply instructions to a boblm-delivered message.
pub fn with_reply_trailer(content: &str, trailer: ReplyTrailer) -> String {
    format!("{}\n\n{}", content.trim_end(), trailer.text())
}

pub fn parse_role(role: &str, difficulty: Option<&str>) -> Result<(Role, Difficulty), String> {
    if role.trim() == "grunt" {
        return Err("The grunt role was retired. Call spawn_subagent with role implementer for mechanical work.".into());
    }
    let role = Role::parse(role.trim()).ok_or_else(|| {
        format!(
            "role must be implementer, reviewer or planner; {} is not a role.",
            boblm_protocol::client::shown(role)
        )
    })?;
    let Some(value) = difficulty.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok((role, Difficulty::Simple));
    };
    if role == Role::Reviewer {
        return Err("Reviewers use fixed effort. Omit difficulty and try again.".into());
    }
    let difficulty = Difficulty::parse(value).ok_or_else(|| {
        format!(
            "The difficulty {} is invalid. Use simple or hard.",
            boblm_protocol::client::shown(value)
        )
    })?;
    Ok((role, difficulty))
}

/// The Codex plan and OpenAI API readings from stored account usage, as routing reads them.
fn codex_readings(reader: &boblm_store::Reader) -> Result<Vec<AccountReading>, String> {
    let usages = reader
        .account_usages(None)
        .map_err(|error| format!("Could not read account usage for role routing: {error}."))?;
    let sessions = reader
        .sessions()
        .map_err(|error| format!("Could not read account keys for role routing: {error}."))?;
    let keyed: Vec<(&str, &str)> = sessions
        .iter()
        .filter_map(|session| {
            Some((
                session.account_key.as_deref()?,
                session.account_id.as_deref()?,
            ))
        })
        .collect();
    let mut readings = Vec::new();
    for usage in usages {
        let account = match usage.provider.as_str() {
            "claude" => continue,
            "codex" => {
                if keyed.iter().any(|(key, id)| {
                    *key == boblm_tuning::CODEX_ACCOUNT_KEY_PLAN && *id == usage.account_id
                }) {
                    AccountKind::CodexPlan
                } else if keyed.iter().any(|(key, id)| {
                    *key == boblm_tuning::CODEX_ACCOUNT_KEY_API && *id == usage.account_id
                }) {
                    AccountKind::OpenAiApi
                } else {
                    AccountKind::CodexPlan
                }
            }
            _ => continue,
        };
        readings.push(AccountReading {
            account,
            weekly_used_percent: usage.weekly.as_ref().map(|weekly| weekly.used_percent),
            weekly_resets_at: usage.weekly.as_ref().and_then(|weekly| weekly.resets_at),
            five_hour_used_percent: usage.five_hour.as_ref().map(|window| window.used_percent),
            five_hour_resets_at: usage.five_hour.as_ref().and_then(|window| window.resets_at),
        });
    }
    Ok(readings)
}

/// Whether a reviewer step may run a web search now: the reviewer resolver's checks without
/// its chat caps (`search_step_gate`), fed by the stored account readings and exhaustion marks.
pub fn search_step_allowed(
    store: &Store,
    step: StepId,
    now: i64,
    gates: (bool, bool),
) -> Result<(), String> {
    let reader = store
        .reader()
        .map_err(|error| format!("Could not read account usage: {error}."))?;
    let readings = codex_readings(&reader)?;
    let exhausted = reader
        .role_exhaustions()
        .map_err(|error| format!("Could not read role exhaustion marks: {error}."))?;
    boblm_tuning::search_step_gate(step, &readings, &exhausted, now, gates)
}

/// Resolve a role from stored account readings, exhaustion marks and API headroom.
pub fn resolve_route(
    store: &Store,
    role: Role,
    difficulty: Difficulty,
    enabled: EnabledAccounts,
) -> Result<ChosenRoute, String> {
    resolve_route_with(store, role, difficulty, enabled, true)
}

/// The model a new owner chat starts with: the one a planner spawn would get right now, so
/// the owner's default follows the plan rotation (ADR 0023). It reads allowance readings and
/// exhaustion marks only. Open-chat caps limit agent spawns, never owner chats, so they are
/// ignored here. `None` when no planner model has allowance; the browser then keeps its
/// compiled default.
pub fn suggested_chat_model(store: &Store, enabled: EnabledAccounts) -> Option<&'static str> {
    resolve_route_with(store, Role::Planner, Difficulty::Simple, enabled, false)
        .ok()
        .map(|route| route.model)
}

/// `resolve_route`, optionally ignoring the open-chat provider caps.
fn resolve_route_with(
    store: &Store,
    role: Role,
    difficulty: Difficulty,
    enabled: EnabledAccounts,
    apply_caps: bool,
) -> Result<ChosenRoute, String> {
    let reader = store
        .reader()
        .map_err(|error| format!("Could not read account usage for role routing: {error}."))?;
    let exhausted = reader
        .role_exhaustions()
        .map_err(|error| format!("Could not read role exhaustion marks: {error}."))?;
    let mut readings = codex_readings(&reader)?;
    let now_ms = unix_millis();
    let mut counts = if apply_caps {
        reader.open_provider_counts().map_err(|error| {
            format!(
                "Could not count provider chats: {error}. Try again after storage is available."
            )
        })?
    } else {
        boblm_tuning::ProviderCounts::default()
    };
    counts.enabled_plan = [
        enabled
            .plan
            .contains(&boblm_tuning::CLAUDE_ACCOUNT_KEY_PLAN_A),
        enabled
            .plan
            .contains(&boblm_tuning::CLAUDE_ACCOUNT_KEY_PLAN_B),
    ];
    counts.enabled_api = [
        enabled
            .api
            .contains(&boblm_tuning::CLAUDE_ACCOUNT_KEY_API_A),
        enabled
            .api
            .contains(&boblm_tuning::CLAUDE_ACCOUNT_KEY_API_B),
    ];
    let accounts = crate::claude_account::plan_accounts(store, enabled.plan)?;
    let candidates: Vec<_> = accounts
        .iter()
        .filter(|account| {
            boblm_tuning::provider_group("claude", boblm_tuning::MODEL_SONNET, Some(account.key))
                .is_none_or(|group| {
                    counts
                        .spawn_rejection(group, role == Role::Reviewer)
                        .is_none()
                })
        })
        .cloned()
        .collect();
    let plan = boblm_tuning::claude_accounts::choose(&candidates, now_ms / 1000);
    counts.unavailable_plan = [plan.is_none(); 2];
    // The Haiku plan reviewer step stops at its own lower ceiling; among the accounts under it,
    // the shared earliest-reset rule still picks. Over the ceiling, the shared pick's reading
    // lets the resolver refuse with a reason naming the ceiling.
    let plan = if role == Role::Reviewer {
        boblm_tuning::claude_accounts::choose_below(
            &candidates,
            now_ms / 1000,
            boblm_tuning::ROLE_REVIEWER_CLAUDE_PLAN_MAX_WEEKLY_PERCENT,
        )
        .or(plan)
    } else {
        plan
    };
    // When open-chat caps or the allowance cutoff leave no candidate, keep the reading of the
    // account the owner rule would pick, so the plan still sorts by its real reset and the
    // resolver refuses it with the cap or allowance reason, not as an unknown reading.
    let reading =
        plan.or_else(|| boblm_tuning::claude_accounts::choose_for_owner(&accounts, now_ms / 1000));
    readings.push(AccountReading {
        account: AccountKind::ClaudePlan,
        weekly_used_percent: reading
            .and_then(|account| account.used_percent)
            .or_else(|| reading.is_none().then_some(100.0)),
        weekly_resets_at: reading.and_then(|account| account.resets_at),
        // Claude's five-hour window passes on its own and never moves work (ADR 0047).
        five_hour_used_percent: None,
        five_hour_resets_at: None,
    });
    let api = crate::claude_account::choose_api_from(store, enabled.api, now_ms / 1000)?;
    counts.unavailable_api = [api.is_none(); 2];
    let mut exhausted = exhausted;
    // New quota failures mark individual Claude API accounts. Retain a legacy global
    // mark for A until its original expiry, without blocking a newly enabled B.
    if api.is_some_and(|key| key != boblm_tuning::CLAUDE_ACCOUNT_KEY_API_A) {
        exhausted.retain(|mark| mark.step != StepId::ReviewerClaudeApi);
    }

    let headroom = reader.api_reviewer_headroom(now_ms)
        .map_err(|error| format!("Could not measure API reviewer headroom: {error}. Try spawning again after storage is available."))?;
    match boblm_tuning::resolve_with_groups(
        role,
        difficulty,
        &readings,
        &exhausted,
        headroom,
        now_ms / 1000,
        counts,
    ) {
        RouteOutcome::Chosen(mut route) => {
            route.account_key = match route.account {
                AccountKind::ClaudePlan => plan.map(|account| account.key),
                AccountKind::ClaudeApi => api,
                _ => None,
            };
            if role != Role::Reviewer
                && route.account == AccountKind::ClaudePlan
                && let Some(account) = plan
            {
                let label = if account.key == boblm_tuning::CLAUDE_ACCOUNT_KEY_PLAN_B {
                    "Claude plan B"
                } else {
                    "Claude plan A"
                };
                route.reason = route.reason.replace("Claude plan", label);
            }
            Ok(route)
        }
        RouteOutcome::Exhausted(rejections) => {
            let reasons = rejections
                .iter()
                .map(|rejection| rejection.reason.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            if role == Role::Planner {
                // The next time either plan could take a planner: a weekly reset, a full
                // Codex five-hour window passing, or a quota mark expiring.
                let codex = readings
                    .iter()
                    .filter(|reading| reading.account == AccountKind::CodexPlan);
                let reset = accounts
                    .iter()
                    .filter_map(|account| account.resets_at.or(account.exhausted_until))
                    .chain(codex.clone().filter_map(|reading| reading.weekly_resets_at))
                    .chain(codex.filter_map(|reading| {
                        (reading.five_hour_used_percent
                            >= Some(boblm_tuning::CODEX_PLAN_MAX_FIVE_HOUR_PERCENT))
                        .then_some(reading.five_hour_resets_at)
                        .flatten()
                    }))
                    .chain(
                        exhausted
                            .iter()
                            .filter(|mark| {
                                boblm_tuning::PLANNER_STEPS
                                    .iter()
                                    .any(|step| step.id == mark.step)
                            })
                            .map(|mark| mark.until),
                    )
                    .filter(|reset| *reset > now_ms / 1000)
                    .min();
                let reset = reset
                    .and_then(|time| chrono::DateTime::from_timestamp(time, 0))
                    .map(|time| time.format("%Y-%m-%d %H:%M:%S UTC").to_string())
                    .unwrap_or_else(|| "a time the plans have not reported".into());
                Err(format!(
                    "No planner model is available until the earliest plan reset at {reset}. {reasons}"
                ))
            } else {
                let advice = if rejections
                    .iter()
                    .any(|rejection| boblm_tuning::is_cap_reason(&rejection.reason))
                {
                    format!(" {}", boblm_tuning::CAP_ADVICE)
                } else {
                    String::new()
                };
                Err(format!(
                    "No {} step is available: {reasons}{advice}",
                    role.label()
                ))
            }
        }
    }
}

pub fn account_key_for_route(route: &ChosenRoute) -> Option<&'static str> {
    match route.account {
        AccountKind::CodexPlan => Some(boblm_tuning::CODEX_ACCOUNT_KEY_PLAN),
        AccountKind::OpenAiApi => Some(boblm_tuning::CODEX_ACCOUNT_KEY_API),
        AccountKind::ClaudeApi | AccountKind::ClaudePlan => route.account_key,
        AccountKind::DeepSeek | AccountKind::Fireworks => None,
    }
}

pub fn route_json(route: &ChosenRoute) -> Value {
    json!({
        "role": route.role.as_str(),
        "difficulty": route.difficulty.as_str(),
        "model": route.model,
        "modelLabel": boblm_tuning::model_display(route.model),
        "effort": route.effort,
        "account": route.account_key.unwrap_or(route.account.as_str()),
        "accountKind": route.account.as_str(),
        "step": route.step.as_str(),
        "reason": route.reason,
    })
}

pub fn route_from_json(value: &Value) -> Result<Value, String> {
    let object = value
        .as_object()
        .ok_or("The stored role routing receipt is not an object. Start a new request.")?;
    for field in [
        "role",
        "difficulty",
        "model",
        "effort",
        "account",
        "step",
        "reason",
    ] {
        if object.get(field).and_then(Value::as_str).is_none() {
            return Err(format!(
                "The stored role routing receipt has no {field}. Start a new request."
            ));
        }
    }
    Ok(value.clone())
}

pub fn route_session_model(route: &ChosenRoute) -> (&'static str, &'static str) {
    (route.model, route.effort)
}

pub fn step_label(step: StepId) -> &'static str {
    step.label()
}

/// Resolve the requested folder inside the caller's project. Relative paths are joined
/// to the project root; symlinks and `..` cannot escape it after canonicalization.
pub fn working_directory(
    store: &Store,
    caller: &Session,
    requested: Option<&str>,
) -> Result<String, String> {
    let project_id = caller
        .project_id
        .as_deref()
        .ok_or("Your chat has no project, so a subagent cannot inherit a working folder.")?;
    let project = store
        .reader()
        .map_err(|error| format!("Could not read your project: {error}."))?
        .project(project_id)
        .map_err(|error| format!("Could not read your project: {error}."))?
        .ok_or("Your project no longer exists. Reload the chat list and try again.")?;
    let root = std::fs::canonicalize(&project.path).map_err(|error| {
        format!(
            "The project folder {} cannot be used: {error}. Restore the folder and try again.",
            project.path
        )
    })?;
    let requested = requested.unwrap_or(&caller.working_directory);
    let path = Path::new(requested);
    let candidate: PathBuf = if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    };
    let candidate = std::fs::canonicalize(&candidate).map_err(|error| {
        format!(
            "The subagent working folder {} cannot be used: {error}. Give a folder inside your project.",
            candidate.display()
        )
    })?;
    if !candidate.is_dir() {
        return Err(format!(
            "The subagent working folder {} is not a directory. Give an existing folder inside your project.",
            candidate.display()
        ));
    }
    if !candidate.starts_with(&root) {
        return Err(format!(
            "The subagent working folder {} is outside your project {}. Give a folder inside it.",
            candidate.display(),
            root.display()
        ));
    }
    Ok(candidate.to_string_lossy().into_owned())
}

/// Open subagents of one root, newest last, with idle time from their last stored event.
pub fn open_subagents(store: &Store, root_session_id: &str) -> Result<Vec<Value>, String> {
    let reader = store
        .reader()
        .map_err(|error| format!("Could not read open subagents: {error}."))?;
    let now = unix_millis();
    let mut open = Vec::new();
    for session in reader
        .sessions()
        .map_err(|error| format!("Could not read open subagents: {error}."))?
    {
        if session.root_session_id.as_deref() != Some(root_session_id) || session.archived {
            continue;
        }
        let last = reader
            .last_activity(&session.id)
            .map_err(|error| format!("Could not read a subagent's idle time: {error}."))?;
        let idle = (now.saturating_sub(last) / 1000).max(0);
        open.push(if session.role.as_deref() == Some("reviewer") {
            json!({
                "sessionId": session.id,
                "name": session.name,
                "role": session.role,
                "idleSeconds": idle,
            })
        } else {
            json!({
                "sessionId": session.id,
                "name": session.name,
                "role": session.role,
                "model": session.model,
                "modelLabel": boblm_tuning::model_display(&session.model),
                "effort": session.effort,
                "idleSeconds": idle,
            })
        });
    }
    Ok(open)
}

pub fn is_subagent(session: &Session) -> bool {
    session.parent_session_id.is_some() || session.root_session_id.is_some()
}

pub fn role_spawn_result(
    session: SessionInfo,
    already_accepted: bool,
    dispatch_failed: bool,
    route: Value,
    open: Vec<Value>,
) -> Value {
    let reviewer = session.role.as_deref() == Some("reviewer");
    if reviewer {
        // Reviews are graded blind: the parent learns nothing about the model or provider.
        // The full routing stays in the stored receipt and the owner's web UI.
        let mut session = json!(session);
        blind_session(&mut session);
        return json!({
            "sessionId": session["sessionId"],
            "messageId": session["sessionId"],
            "accepted": true,
            "alreadyAccepted": already_accepted,
            "dispatchFailed": dispatch_failed,
            "session": session,
            "openSubagents": open,
        });
    }
    json!({
        "sessionId": session.session_id,
        "messageId": session.session_id,
        "accepted": true,
        "alreadyAccepted": already_accepted,
        "dispatchFailed": dispatch_failed,
        "session": session,
        "routing": route,
        "openSubagents": open,
    })
}

/// Remove the model, effort, provider and account facts from a serialized `SessionInfo`
/// when it describes a reviewer, so agents grade reviews blind. Other roles are untouched.
pub fn blind_reviewer_session(session: &mut Value) {
    if session["role"] == "reviewer" {
        blind_session(session);
    }
}

fn blind_session(session: &mut Value) {
    if let Some(object) = session.as_object_mut() {
        object.remove("agent");
        object.remove("agentSessionId");
    }
    if let Some(status) = session.get_mut("status").and_then(Value::as_object_mut) {
        for field in [
            "accountKey",
            "accountUsage",
            "usage",
            "model",
            "modelLabel",
            "effort",
            "speed",
        ] {
            status.remove(field);
        }
    }
}

fn unix_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| i64::try_from(duration.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

#[cfg(test)]
mod receipt_tests {
    use super::route_from_json;

    #[test]
    fn a_receipt_that_stored_the_old_deepseek_account_name_still_reads() {
        let old = serde_json::json!({
            "role":"implementer","difficulty":"simple","model":"deepseek-ai/DeepSeek-V4.1-Flash-1214",
            "effort":"medium","account":"deepseek","accountKind":"deepseek",
            "step":"implementer-deepseek","reason":"DeepSeek fallback"
        });
        assert_eq!(route_from_json(&old).unwrap(), old);
    }
}
