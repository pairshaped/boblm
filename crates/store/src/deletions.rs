#[path = "deletions.generated.rs"]
pub(crate) mod sql;
use crate::{Error, Reader, Result, Store};
pub use sql::AgentReceiptRow as AgentDeletionReceipt;

impl Reader {
    pub fn session_deleted(&self, id: &str) -> Result<bool> {
        Ok(!sql::was_deleted(&self.conn, sql::WasDeletedParams { id })?.is_empty())
    }
    pub fn agent_deletion_receipt(&self, request_id: &str) -> Result<Option<AgentDeletionReceipt>> {
        Ok(sql::agent_receipt(&self.conn, sql::AgentReceiptParams { request_id })?.pop())
    }
    pub fn deletion_actor(&self, id: &str) -> Result<Option<String>> {
        Ok(
            sql::deletion_actor(&self.conn, sql::DeletionActorParams { id })?
                .pop()
                .flatten(),
        )
    }
    /// True when the chat was deleted and had been a throwaway, so a retried archive request
    /// on it can answer as the first one did (ADR 0056).
    pub fn deleted_throwaway(&self, id: &str) -> Result<bool> {
        Ok(
            sql::deleted_throwaway(&self.conn, sql::DeletedThrowawayParams { id })?
                .first()
                .copied()
                .unwrap_or(false),
        )
    }
    /// Check the whole deletion set, the chat and its subagents, for anything that would refuse
    /// the deletion, so the caller can stop before it stops an agent or removes a row.
    pub fn check_deletion(&self, id: &str) -> Result<()> {
        check_set(&self.conn, id)
    }
    /// The one deleted throwaway in the caller's project whose ID starts with `prefix`, for an
    /// archive request retried after the chat was deleted (ADR 0056). None when there is no
    /// such chat or the prefix matches more than one. A receipt written before it recorded a
    /// project is found by its full ID alone. An empty prefix matches nothing.
    pub fn deleted_throwaway_in_project(
        &self,
        prefix: &str,
        caller: &str,
    ) -> Result<Option<String>> {
        if prefix.trim().is_empty() {
            return Ok(None);
        }
        let mut found = sql::deleted_throwaways_in_project(
            &self.conn,
            sql::DeletedThrowawaysInProjectParams { prefix, caller },
        )?;
        Ok(if found.len() == 1 { found.pop() } else { None })
    }
    pub fn deleted_uploads(&self) -> Result<Vec<String>> {
        Ok(sql::pending_uploads(&self.conn)?)
    }
}
impl Store {
    /// Purge archived chat content and retain only its deletion receipt and upload cleanup paths.
    /// A root chat also deletes its subagents in the same transaction.
    pub fn delete_session(&self, id: &str) -> Result<()> {
        let mut conn = self.writer.lock().map_err(|_| Error::Poisoned)?;
        let tx = conn.transaction()?;
        let subagents = sql::subagents(&tx, sql::SubagentsParams { id })?;
        delete_one(&tx, id, None)?;
        for subagent in subagents {
            delete_one(&tx, &subagent, None)?;
        }
        tx.commit()?;
        Ok(())
    }
    /// Reserve a chat and its subagents for deletion, after checking that nothing in the set
    /// refuses it. While the reservation lasts, no cross-provider handoff or credential save can
    /// start on any chat in the set, so the check stays true until the deletion finishes.
    /// Release it when the deletion does not happen; deleting the chat removes it.
    pub fn reserve_deletion(&self, id: &str, now: i64) -> Result<()> {
        let mut conn = self.writer.lock().map_err(|_| Error::Poisoned)?;
        let tx = conn.transaction()?;
        if !sql::was_deleted(&tx, sql::WasDeletedParams { id })?.is_empty() {
            return Ok(());
        }
        check_set(&tx, id)?;
        sql::reserve_set(&tx, sql::ReserveSetParams { id, now: Some(now) })?;
        tx.commit()?;
        Ok(())
    }
    pub fn release_deletion(&self, id: &str) -> Result<()> {
        let mut conn = self.writer.lock().map_err(|_| Error::Poisoned)?;
        let tx = conn.transaction()?;
        sql::release_set(&tx, sql::ReleaseSetParams { id })?;
        tx.commit()?;
        Ok(())
    }
    /// Delete a chat only if it is still stale at `cutoff`, judged inside the deleting
    /// transaction (ADR 0057). False, with nothing deleted, when a message, reopen, question or
    /// other activity arrived since the caller last looked.
    pub fn delete_session_if_stale(&self, id: &str, cutoff: i64) -> Result<bool> {
        let mut conn = self.writer.lock().map_err(|_| Error::Poisoned)?;
        let tx = conn.transaction()?;
        if !crate::stale_chats::is_stale(&tx, id, cutoff)? {
            return Ok(false);
        }
        let subagents = sql::subagents(&tx, sql::SubagentsParams { id })?;
        delete_one(&tx, id, None)?;
        for subagent in subagents {
            delete_one(&tx, &subagent, None)?;
        }
        tx.commit()?;
        Ok(true)
    }
    /// Resolve within the caller's project and check the entire deletion set. The
    /// transaction that deletes the chats repeats these checks before committing.
    pub fn prepare_agent_deletion(
        &self,
        request_id: &str,
        caller: &str,
        prefix: &str,
    ) -> Result<AgentDeletionReceipt> {
        let conn = self.writer.lock().map_err(|_| Error::Poisoned)?;
        agent_deletion(&conn, request_id, caller, prefix)
    }
    pub fn delete_session_by_agent(
        &self,
        id: &str,
        request_id: &str,
        caller: &str,
        prefix: &str,
    ) -> Result<()> {
        let mut conn = self.writer.lock().map_err(|_| Error::Poisoned)?;
        let tx = conn.transaction()?;
        let receipt = agent_deletion(&tx, request_id, caller, prefix)?;
        if receipt.session_id != id {
            return Err(Error::ChatDeletion("The chat prefix now selects a different chat. Inspect it and use its full ID with a fresh requestId.".into()));
        }
        if !sql::agent_receipt(&tx, sql::AgentReceiptParams { request_id })?.is_empty() {
            return Ok(());
        }
        let subagents = sql::subagents(&tx, sql::SubagentsParams { id })?;
        delete_one(&tx, id, Some(caller))?;
        for subagent in subagents {
            delete_one(&tx, &subagent, Some(caller))?;
        }
        sql::save_agent_receipt(
            &tx,
            sql::SaveAgentReceiptParams {
                request_id,
                caller,
                session_id_prefix: prefix,
                session_id: id,
            },
        )?;
        tx.commit()?;
        Ok(())
    }
    pub fn forget_deleted_upload(&self, path: &str) -> Result<()> {
        let mut conn = self.writer.lock().map_err(|_| Error::Poisoned)?;
        sql::upload_removed(&mut *conn, sql::UploadRemovedParams { path })?;
        Ok(())
    }
}

/// Refuse a deletion that cannot proceed: the chat is mid-handoff or saving a credential. Every
/// refusal is raised before any side effect, so a refused deletion changes nothing.
fn deletable(conn: &rusqlite::Connection, id: &str) -> Result<()> {
    if sql::archived(conn, sql::ArchivedParams { id })?.is_empty() {
        return Err(Error::ChatDeletion(
            "This chat does not exist. Reload the list if it is already gone.".into(),
        ));
    }
    if sql::mid_handoff(conn, sql::MidHandoffParams { id })?
        .first()
        .copied()
        .flatten()
        .unwrap_or(0)
        != 0
    {
        return Err(Error::ChatDeletion("This chat is handing off to another provider right now. Wait for the handoff to finish, then delete it.".into()));
    }
    if sql::saving_credentials(conn, sql::SavingCredentialsParams { id })?
        .first()
        .copied()
        .unwrap_or(0)
        != 0
    {
        return Err(Error::ChatDeletion("This chat is saving a credential. Wait for that operation to finish before deleting it.".into()));
    }
    Ok(())
}

/// Check the chat and every subagent in its deletion set that is not already deleted.
fn check_set(conn: &rusqlite::Connection, id: &str) -> Result<()> {
    if !sql::was_deleted(conn, sql::WasDeletedParams { id })?.is_empty() {
        return Ok(());
    }
    deletable(conn, id)?;
    for subagent in sql::subagents(conn, sql::SubagentsParams { id })? {
        if sql::was_deleted(conn, sql::WasDeletedParams { id: &subagent })?.is_empty() {
            deletable(conn, &subagent)?;
        }
    }
    Ok(())
}

/// Whether a deletion currently holds this chat (ADR 0030). A handoff or credential save may
/// not start on it, so the checks the deletion made stay true until it finishes.
pub(crate) fn reserved(conn: &rusqlite::Connection, id: &str, now: i64) -> Result<bool> {
    let ttl = i64::try_from(boblm_tuning::DELETION_RESERVATION_TTL.as_millis()).unwrap_or(i64::MAX);
    Ok(sql::reserved(
        conn,
        sql::ReservedParams {
            id,
            after: now.saturating_sub(ttl),
        },
    )?
    .first()
    .copied()
    .unwrap_or(0)
        > 0)
}

fn delete_one(tx: &rusqlite::Transaction<'_>, id: &str, actor: Option<&str>) -> Result<()> {
    if !sql::was_deleted(tx, sql::WasDeletedParams { id })?.is_empty() {
        return Ok(());
    }
    deletable(tx, id)?;
    // `subagent_grades` is deliberately not purged: a grade outlives its chat (ADR 0048).
    sql::queue_uploads(tx, sql::QueueUploadsParams { id })?;
    sql::attachments(tx, sql::AttachmentsParams { id })?;
    sql::messages(tx, sql::MessagesParams { id })?;
    sql::tools(tx, sql::ToolsParams { id })?;
    sql::events(tx, sql::EventsParams { id })?;
    sql::schedules(tx, sql::SchedulesParams { id })?;
    sql::secrets(tx, sql::SecretsParams { id })?;
    sql::spawns(tx, sql::SpawnsParams { id })?;
    sql::reports(tx, sql::ReportsParams { id })?;
    sql::list_events(tx, sql::ListEventsParams { id })?;
    sql::receipt(
        tx,
        sql::ReceiptParams {
            id,
            deleted_by_session_id: actor,
        },
    )?;
    sql::session(tx, sql::SessionParams { id })?;
    crate::session_list::append(
        tx,
        id,
        "deleted",
        &serde_json::json!({}),
        crate::events::now_ms(),
    )?;
    Ok(())
}

fn agent_deletion(
    conn: &rusqlite::Connection,
    request_id: &str,
    caller: &str,
    prefix: &str,
) -> Result<AgentDeletionReceipt> {
    if let Some(receipt) = sql::agent_receipt(conn, sql::AgentReceiptParams { request_id })?.pop() {
        if receipt.caller == caller && receipt.session_id_prefix == prefix {
            return Ok(receipt);
        }
        return Err(Error::ChatDeletion("This requestId was already used by another caller or with a different chat prefix. Use a fresh UUID for a new deletion.".into()));
    }
    let targets = sql::project_targets(conn, sql::ProjectTargetsParams { caller })?;
    let exact = targets.iter().find(|target| target.id == prefix);
    let matches = targets
        .iter()
        .filter(|target| target.id.starts_with(prefix))
        .collect::<Vec<_>>();
    let target = match (exact, matches.as_slice()) {
        (Some(target), _) => target,
        (None, [target]) => *target,
        (None, []) => return Err(Error::ChatDeletion("No matching chat is available in your project. Use inspect_peer with a chat ID from your project.".into())),
        _ => return Err(Error::ChatDeletion("More than one chat in your project matches this prefix. Use the full chat ID.".into())),
    };
    let subagents = sql::subagents(conn, sql::SubagentsParams { id: &target.id })?;
    if subagents
        .iter()
        .any(|id| !targets.iter().any(|session| &session.id == id))
    {
        return Err(Error::ChatDeletion("No matching chat is available in your project. Use inspect_peer with a chat ID from your project.".into()));
    }
    if target.id == caller || subagents.iter().any(|id| id == caller) {
        return Err(Error::ChatDeletion("You cannot delete your own chat, including through its root's cascade. Ask another chat to delete it after your work is finished.".into()));
    }
    for id in std::iter::once(&target.id).chain(subagents.iter()) {
        if sql::pending_questions(conn, sql::PendingQuestionsParams { id })?
            .first()
            .copied()
            .unwrap_or(0)
            != 0
        {
            return Err(Error::ChatDeletion("This chat or one of its subagents has an unanswered owner question. Wait for an answer, or retire or defer the question, before deleting the chat.".into()));
        }
    }
    Ok(AgentDeletionReceipt {
        request_id: request_id.into(),
        caller: caller.into(),
        session_id_prefix: prefix.into(),
        session_id: target.id.clone(),
    })
}
