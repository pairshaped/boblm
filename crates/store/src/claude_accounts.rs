//! Durable account limits and per-chat handoff exclusions (ADR 0047).
#[path = "claude_accounts.generated.rs"]
mod sql;
use crate::{Error, Reader, Result, Store};

/// A selected destination and the source reset window that prevents returning early.
#[derive(Debug, Clone)]
pub struct ClaudeHandoff {
    pub source: String,
    pub target: String,
    pub account_id: Option<String>,
    pub source_reset: i64,
}

impl Reader {
    pub fn claude_account_exhaustions(&self) -> Result<Vec<(String, i64)>> {
        Ok(sql::exhaustions(&self.conn)?
            .into_iter()
            .map(|row| (row.account_key, row.until))
            .collect())
    }
    pub fn claude_account_handoffs(&self, session: &str) -> Result<Vec<(String, i64)>> {
        Ok(sql::handoffs(&self.conn, sql::HandoffsParams { session })?
            .into_iter()
            .map(|row| (row.account_key, row.until))
            .collect())
    }
    pub fn claude_account_needs_continuation(&self, session: &str) -> Result<bool> {
        Ok(
            !sql::needs_continuation(&self.conn, sql::NeedsContinuationParams { session })?
                .is_empty(),
        )
    }
}

impl Store {
    /// Pin a newly created chat, before its runner can start.
    pub fn set_claude_account_key(&self, session: &str, key: &str) -> Result<()> {
        let mut conn = self.writer.lock().map_err(|_| Error::Poisoned)?;
        let tx = conn.transaction()?;
        crate::sessions::sql::set_account_key(
            &tx,
            crate::sessions::sql::SetAccountKeyParams {
                id: session,
                account_key: Some(key),
            },
        )?;
        tx.commit()?;
        Ok(())
    }
    /// A quota rejection marks only this account, including for owner-created chats.
    pub fn exhaust_claude_account(
        &self,
        session: &str,
        key: &str,
        until: i64,
        plan: bool,
    ) -> Result<()> {
        let mut conn = self.writer.lock().map_err(|_| Error::Poisoned)?;
        let tx = conn.transaction()?;
        sql::exhaust(
            &tx,
            sql::ExhaustParams {
                account_key: key,
                until,
            },
        )?;
        if plan {
            sql::limited(&tx, sql::LimitedParams { session })?;
        }
        tx.commit()?;
        Ok(())
    }
    /// A later successful turn on the same account no longer needs a cutoff note.
    pub fn clear_claude_account_continuation(&self, session: &str) -> Result<()> {
        if !self.reader()?.claude_account_needs_continuation(session)? {
            return Ok(());
        }
        let mut conn = self.writer.lock().map_err(|_| Error::Poisoned)?;
        let tx = conn.transaction()?;
        sql::clear_continuation(&tx, sql::ClearContinuationParams { session })?;
        tx.commit()?;
        Ok(())
    }
    /// Called only after the idle child's transcript has been copied successfully.
    /// The key, provider identity, no-return marker and continuation commit together.
    pub fn handoff_claude_account(
        &self,
        session: &str,
        change: &ClaudeHandoff,
        now: i64,
    ) -> Result<()> {
        let mut conn = self.writer.lock().map_err(|_| Error::Poisoned)?;
        let tx = conn.transaction()?;
        apply_handoff(&tx, session, change, now)?;
        tx.commit()?;
        Ok(())
    }

    /// The owner's manual move (ADR 0047). The chat must still be archived by the move,
    /// still on the source account and without accepted input, checked in the same
    /// transaction as the switch so input accepted since the move began wins. Returns false,
    /// changing nothing, when any of that no longer holds.
    pub fn move_claude_account(
        &self,
        session: &str,
        change: &ClaudeHandoff,
        now: i64,
    ) -> Result<bool> {
        let mut conn = self.writer.lock().map_err(|_| Error::Poisoned)?;
        let tx = conn.transaction()?;
        let Some(guard) = sql::move_guard(&tx, sql::MoveGuardParams { session })?.pop() else {
            return Ok(false);
        };
        let current = guard
            .account_key
            .as_deref()
            .unwrap_or(boblm_tuning::CLAUDE_ACCOUNT_KEY_PLAN_A);
        if !guard.archived || guard.pending.unwrap_or(0) != 0 || current != change.source {
            return Ok(false);
        }
        apply_handoff(&tx, session, change, now)?;
        tx.commit()?;
        Ok(true)
    }
}

fn apply_handoff(
    tx: &rusqlite::Transaction<'_>,
    session: &str,
    change: &ClaudeHandoff,
    now: i64,
) -> Result<()> {
    let ClaudeHandoff {
        source,
        target,
        account_id,
        source_reset: until,
    } = change;
    crate::sessions::sql::set_account_key(
        tx,
        crate::sessions::sql::SetAccountKeyParams {
            id: session,
            account_key: Some(target),
        },
    )?;
    crate::sessions::sql::set_account(
        tx,
        crate::sessions::sql::SetAccountParams {
            id: session,
            account_id: account_id.as_deref(),
        },
    )?;
    sql::record_handoff(
        tx,
        sql::RecordHandoffParams {
            session,
            account_key: source,
            until: *until,
        },
    )?;
    // Callers move only a quiet chat: the newest activity is a turn result, so the jobs
    // snapshot before the latest result is the inventory the last turn ended with. That turn
    // relies on a job's completion notice to wake it, and the notice lives inside the child
    // this move stops. The jobs have finished (a move needs an empty inventory) but no turn
    // started, so nothing would wake the chat on the new account.
    let lost_wake = sql::jobs_at_last_result(tx, sql::JobsAtLastResultParams { session })?
        .first()
        .is_some_and(
            |tasks| matches!(tasks, Some(rusqlite::types::Value::Integer(count)) if *count > 0),
        );
    let cut_off = cut_off_recently(tx, session, now)?;
    let content = match (lost_wake, cut_off) {
        (false, false) => None,
        (true, false) => Some(LOST_WAKE_NOTE.to_owned()),
        (false, true) => Some(CUT_OFF_NOTE.to_owned()),
        (true, true) => Some(format!("{CUT_OFF_NOTE} {LOST_WAKE_NOTE}")),
    };
    if let Some(content) = content {
        let uuid = uuid::Uuid::new_v4().to_string();
        crate::messages::sql::append(
            tx,
            crate::NewMessage {
                uuid: &uuid,
                session,
                role: "user",
                content: &content,
                delivery_state: "queued",
                created_at: now,
            },
        )?;
        crate::events::append(
            tx,
            session,
            "message_appended",
            serde_json::json!({"uuid":uuid,"role":"user","content":content,"delivery_state":"queued"}),
            now,
        )?;
    }
    // The row goes only with the note that answers it.
    if cut_off {
        sql::clear_continuation(tx, sql::ClearContinuationParams { session })?;
    }
    crate::events::append(
        tx,
        session,
        "agent_event",
        serde_json::json!({"type":"system","subtype":"claude_account_changed","previous":source,"account_key":target}),
        now,
    )?;
    Ok(())
}

const CUT_OFF_NOTE: &str = "Your last turn was cut off by the Claude account limit. BobLM moved this conversation to another account. Continue from where you stopped.";
const LOST_WAKE_NOTE: &str = "BobLM moved this conversation to another Claude account while your last turn was waiting on background commands, and their completion notices were lost in the move. Check each command's output and exit status, then continue your work.";

/// Whether the move needs a "your turn was cut off" note. A marked cut-off (a weekly limit that
/// marked the account, so a continuation row exists) keeps its note until a successful turn
/// clears the row, however long the chat waited for a destination. An unmarked cut-off, whose
/// window the message did not name, counts only when it is the chat's last provider error since
/// its previous account change, within `CLAUDE_LIMIT_NOTE_WINDOW` of the move, with no
/// successful turn after it (a context-overflow result is not a success). A five-hour limit
/// never gets a note. The failure time comes from the event log.
fn cut_off_recently(tx: &rusqlite::Transaction<'_>, session: &str, now: i64) -> Result<bool> {
    if !sql::needs_continuation(tx, sql::NeedsContinuationParams { session })?.is_empty() {
        return Ok(true);
    }
    let Some(error) = sql::last_provider_error(tx, sql::LastProviderErrorParams { session })?.pop()
    else {
        return Ok(false);
    };
    let text = match error.text {
        Some(rusqlite::types::Value::Text(text)) => text,
        _ => String::new(),
    };
    let window = boblm_tuning::claude_limit_window(&text);
    let window_ms =
        i64::try_from(boblm_tuning::CLAUDE_LIMIT_NOTE_WINDOW.as_millis()).unwrap_or(i64::MAX);
    let limit = boblm_tuning::is_claude_usage_limit(&text)
        || window != boblm_tuning::ClaudeLimitWindow::Unknown;
    if !limit
        || window == boblm_tuning::ClaudeLimitWindow::FiveHour
        || now.saturating_sub(error.created_at) > window_ms
    {
        return Ok(false);
    }
    Ok(sql::success_after(
        tx,
        sql::SuccessAfterParams {
            session,
            seq: error.seq,
        },
    )?
    .is_empty())
}
