//! The nightly stale-chat check's durable state (ADR 0057): when it last ran, which chats are
//! stale, and the owner's review flag and Keep decision.
#[path = "stale_chats.generated.rs"]
mod sql;

use crate::{Reader, Result, Store};
pub use sql::CandidatesRow as StaleCandidate;

/// Whether an event is real activity in a chat: a message, a question, an archive or reopen, or
/// an agent turn or lifecycle event. State summaries, delivery changes, usage and stream deltas
/// are noise. The `record_chat_activity` trigger in migration 062 applies the same rule.
pub(crate) fn is_activity(kind: &str, payload: &serde_json::Value) -> bool {
    match kind {
        "message_appended" | "questions_changed" | "archive_changed" => true,
        "agent_event" => matches!(
            payload["type"].as_str(),
            Some("assistant" | "user" | "result" | "command_lifecycle")
        ),
        _ => false,
    }
}

/// Clear a chat's review flag because it has new activity or was reopened. Called inside the
/// transaction that records the event, so a flagged chat never shows stale review state.
pub(crate) fn clear_flag(tx: &rusqlite::Transaction<'_>, id: &str, now: i64) -> Result<()> {
    if sql::clear_flag(tx, sql::ClearFlagParams { id })? == 1 {
        announce(tx, id, now)?;
    }
    Ok(())
}

/// Whether a chat is still stale at `cutoff`: no activity since, no unanswered question, not a
/// handoff source, and, when unarchived, nothing outstanding in its queue.
pub(crate) fn is_stale(conn: &rusqlite::Connection, id: &str, cutoff: i64) -> Result<bool> {
    Ok(sql::stale_now(conn, sql::StaleNowParams { id, cutoff })?
        .first()
        .copied()
        .unwrap_or(0)
        > 0)
}

/// Tell every browser the chat's review flag or Keep changed.
fn announce(tx: &rusqlite::Transaction<'_>, id: &str, now: i64) -> Result<()> {
    let state = sql::state(tx, sql::StateParams { id })?
        .pop()
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    crate::session_list::append(
        tx,
        id,
        "review_changed",
        &serde_json::json!({"reviewFlagged": state.review_flagged, "kept": state.kept}),
        now,
    )
}

impl Reader {
    /// Whether a chat is stale at `cutoff` right now (see `is_stale`).
    pub fn is_stale(&self, id: &str, cutoff: i64) -> Result<bool> {
        is_stale(&self.conn, id, cutoff)
    }
    /// When the stale-chat check last ran, in Unix milliseconds.
    pub fn stale_check_last_run(&self) -> Result<Option<i64>> {
        Ok(sql::last_run(&self.conn)?.pop())
    }
    /// Every chat that is not a handoff source, with its last activity.
    pub fn stale_candidates(&self) -> Result<Vec<StaleCandidate>> {
        Ok(sql::candidates(&self.conn)?)
    }
}

impl Store {
    /// Claim this run of the stale-chat check. True when the check has never run or last ran at
    /// least `interval_ms` ago; the claim is recorded in the same transaction, so two ticks, or a
    /// restart, cannot both run it.
    pub fn claim_stale_check(&self, now: i64, interval_ms: i64) -> Result<bool> {
        let mut conn = self.writer.lock().map_err(|_| crate::Error::Poisoned)?;
        let tx = conn.transaction()?;
        let due = match sql::last_run(&tx)?.pop() {
            Some(last) => now.saturating_sub(last) >= interval_ms,
            None => true,
        };
        if due {
            sql::record_run(&tx, sql::RecordRunParams { now })?;
        }
        tx.commit()?;
        Ok(due)
    }
    /// Flag a chat for the owner's review, judged in the flagging statement itself: it is
    /// top-level, not kept, not already flagged, quiet, and has had no activity since `cutoff`.
    /// False when any of that changed since the caller looked, so a Keep or a new message that
    /// raced the check is never overwritten.
    pub fn flag_for_review(&self, id: &str, now: i64, cutoff: i64) -> Result<bool> {
        self.change(id, now, |tx| {
            Ok(sql::flag_if_stale(tx, sql::FlagIfStaleParams { id, cutoff })? == 1)
        })
    }
    /// The owner's Keep or Unkeep of a top-level chat. Keeping also clears the flag. False when
    /// nothing changed, including for a subagent.
    pub fn set_kept(&self, id: &str, kept: bool, now: i64) -> Result<bool> {
        self.change(id, now, |tx| {
            let changed = sql::set_kept(tx, sql::SetKeptParams { id, kept })? == 1;
            if changed && kept {
                sql::set_flag(tx, sql::SetFlagParams { id, flagged: false })?;
            }
            Ok(changed)
        })
    }
    fn change(
        &self,
        id: &str,
        now: i64,
        apply: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<bool>,
    ) -> Result<bool> {
        let mut conn = self.writer.lock().map_err(|_| crate::Error::Poisoned)?;
        let tx = conn.transaction()?;
        let changed = apply(&tx)?;
        if changed {
            announce(&tx, id, now)?;
        }
        tx.commit()?;
        Ok(changed)
    }
}
