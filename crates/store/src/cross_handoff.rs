#[path = "cross_handoff.generated.rs"]
mod sql;

use crate::{Error, Reader, Result, Store, events, messages, sessions};
use rusqlite::{Connection, Transaction};
use serde_json::{Value, json};

#[derive(PartialEq, Eq)]
pub struct HandoffDestination {
    pub source_reset: i64,
    pub agent: String,
    pub model: String,
    pub effort: Option<String>,
    pub account_key: String,
}

pub enum HandoffFlow {
    Normal,
    Requested {
        instruction: String,
        turn_ended: bool,
    },
    Bootstrap(String),
    Moved,
}

pub(crate) fn delivery_target(conn: &Connection, id: &str) -> Result<String> {
    let mut target = id.to_owned();
    while let Some(next) = successor(conn, &target)? {
        target = next;
    }
    Ok(target)
}

fn successor(conn: &Connection, source: &str) -> Result<Option<String>> {
    Ok(sql::successor(conn, sql::SuccessorParams { source })?.pop())
}

pub(crate) fn source_for_replacement(
    conn: &Connection,
    replacement: &str,
) -> Result<Option<String>> {
    Ok(sql::predecessor(conn, sql::PredecessorParams { replacement })?.pop())
}

pub(crate) fn blocks_spawn(conn: &Connection, session: &str) -> Result<bool> {
    Ok(successor(conn, session)?.is_some()
        || !sql::requested(conn, sql::RequestedParams { session })?.is_empty())
}

impl Reader {
    pub fn handoff_successor(&self, source: &str) -> Result<Option<String>> {
        successor(&self.conn, source)
    }

    pub fn delivery_target(&self, id: &str) -> Result<String> {
        delivery_target(&self.conn, id)
    }

    pub(crate) fn handoff_links(&self) -> Result<std::collections::BTreeMap<String, String>> {
        Ok(sql::links(&self.conn)?
            .into_iter()
            .map(|row| (row.source, row.replacement))
            .collect())
    }

    pub fn handoff_source_ids(&self, prefix: &str) -> Result<Vec<String>> {
        Ok(sql::successor_sources(
            &self.conn,
            sql::SuccessorSourcesParams { prefix },
        )?)
    }

    pub fn blocks_handoff_spawn(&self, id: &str) -> Result<bool> {
        blocks_spawn(&self.conn, id)
    }

    pub fn requested_handoff_destination(
        &self,
        session: &str,
    ) -> Result<Option<HandoffDestination>> {
        Ok(
            sql::requested(&self.conn, sql::RequestedParams { session })?
                .pop()
                .map(|row| HandoffDestination {
                    source_reset: row.source_reset,
                    agent: row.agent,
                    model: row.model,
                    effort: row.effort,
                    account_key: row.account_key,
                }),
        )
    }

    pub fn handoff_flow(&self, session: &str) -> Result<HandoffFlow> {
        let row = sql::flow(&self.conn, sql::FlowParams { session })?
            .pop()
            .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        Ok(match (row.replacement, row.bootstrap, row.instruction) {
            (Some(_), _, _) => HandoffFlow::Moved,
            (_, Some(uuid), _) => HandoffFlow::Bootstrap(uuid),
            (_, _, Some(instruction)) => HandoffFlow::Requested {
                instruction,
                turn_ended: row.turn_ended == Some(1),
            },
            _ => HandoffFlow::Normal,
        })
    }

    pub fn is_handoff_replacement(&self, id: &str) -> Result<bool> {
        Ok(!sql::was_replacement(&self.conn, sql::WasReplacementParams { id })?.is_empty())
    }

    pub fn starting_replacements(&self) -> Result<Vec<String>> {
        Ok(sql::starting_replacements(&self.conn)?)
    }

    pub fn handoff_sources_due(&self, cutoff: i64) -> Result<Vec<String>> {
        Ok(sql::due_for_deletion(
            &self.conn,
            sql::DueForDeletionParams { cutoff },
        )?)
    }
}

fn enqueue(
    tx: &Transaction<'_>,
    session: &str,
    uuid: &str,
    role: &str,
    text: &str,
    now: i64,
) -> Result<()> {
    messages::sql::append(
        tx,
        crate::NewMessage {
            uuid,
            session,
            role,
            content: text,
            delivery_state: "queued",
            created_at: now,
        },
    )?;
    events::append(
        tx,
        session,
        "message_appended",
        json!({
            "uuid": uuid, "role": role, "content": text, "delivery_state": "queued",
        }),
        now,
    )
}

impl Store {
    pub fn request_cross_handoff(
        &self,
        session: &str,
        destination: &HandoffDestination,
        now: i64,
    ) -> Result<bool> {
        let mut conn = self.writer.lock().map_err(|_| Error::Poisoned)?;
        let tx = conn.transaction()?;
        // A chat being deleted starts no handoff; the next usage poll asks again if it survives.
        if crate::deletions::reserved(&tx, session, now)? {
            return Ok(false);
        }
        let instruction = uuid::Uuid::new_v4().to_string();
        let inserted = sql::request(
            &tx,
            sql::RequestParams {
                session,
                source_reset: destination.source_reset,
                agent: &destination.agent,
                model: &destination.model,
                effort: destination.effort.as_deref(),
                account_key: &destination.account_key,
                instruction: &instruction,
            },
        )? != 0;
        if inserted {
            enqueue(
                &tx,
                session,
                &instruction,
                "system",
                boblm_tuning::HANDOFF_INSTRUCTION,
                now,
            )?;
        }
        tx.commit()?;
        Ok(inserted)
    }

    pub fn advance_cross_handoff(&self, session: &str, now: i64) -> Result<()> {
        let mut conn = self.writer.lock().map_err(|_| Error::Poisoned)?;
        let tx = conn.transaction()?;
        if let Some(row) = sql::requested(&tx, sql::RequestedParams { session })?.pop()
            && row.turn_ended != 0
        {
            if row.reminders < boblm_tuning::HANDOFF_REMINDERS {
                let instruction = uuid::Uuid::new_v4().to_string();
                sql::remind(
                    &tx,
                    sql::RemindParams {
                        session,
                        instruction: &instruction,
                    },
                )?;
                enqueue(
                    &tx,
                    session,
                    &instruction,
                    "system",
                    boblm_tuning::HANDOFF_INSTRUCTION,
                    now,
                )?;
            } else {
                sql::abandon(&tx, sql::AbandonParams { session })?;
                sql::release_waiting(&tx, sql::ReleaseWaitingParams { session, now })?;
                events::append(
                    &tx,
                    session,
                    "handoff_error",
                    json!({
                        "message": "This chat stayed on its current plan because the agent ended both handoff turns without saving a summary. Waiting messages can now reach this chat."
                    }),
                    now,
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// The control message was rejected or lost with its child before a turn could finish.
    pub fn fail_cross_handoff(&self, session: &str, now: i64) -> Result<()> {
        let mut conn = self.writer.lock().map_err(|_| Error::Poisoned)?;
        let tx = conn.transaction()?;
        if let Some(row) = sql::requested(&tx, sql::RequestedParams { session })?.pop() {
            sql::retire_instruction(
                &tx,
                sql::RetireInstructionParams {
                    uuid: &row.instruction,
                },
            )?;
            sql::fail(&tx, sql::FailParams { session })?;
            sql::release_waiting(&tx, sql::ReleaseWaitingParams { session, now })?;
            events::append(
                &tx,
                session,
                "handoff_error",
                json!({
                    "message": "This chat stayed on its current plan because the agent could not finish the handoff turn. Waiting messages can now reach this chat."
                }),
                now,
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Recover server-authored control input. Ordinary unconfirmed input keeps its normal hold.
    pub fn recover_cross_handoff(&self, session: &str, now: i64) -> Result<bool> {
        let mut conn = self.writer.lock().map_err(|_| Error::Poisoned)?;
        let tx = conn.transaction()?;
        let instruction = sql::requested(&tx, sql::RequestedParams { session })?
            .pop()
            .filter(|row| row.turn_ended == 0)
            .map(|row| row.instruction);
        let bootstrap = sql::bootstrap(&tx, sql::BootstrapParams { session })?.pop();
        let uuid = instruction.or(bootstrap);
        if let Some(uuid) = uuid.as_deref() {
            sql::recover_control(&tx, sql::RecoverControlParams { uuid, now })?;
            sql::reset_instruction(&tx, sql::ResetInstructionParams { session })?;
            events::append(
                &tx,
                session,
                "delivery_changed",
                json!({
                    "uuid": uuid, "delivery_state": "queued", "retry_count": 0,
                }),
                now,
            )?;
        }
        tx.commit()?;
        Ok(uuid.is_some())
    }

    pub fn finish_cross_handoff(
        &self,
        source: &str,
        summary: &str,
        transcript: Option<&str>,
        now: i64,
    ) -> Result<String> {
        let mut conn = self.writer.lock().map_err(|_| Error::Poisoned)?;
        let tx = conn.transaction()?;
        if let Some(replacement) = successor(&tx, source)? {
            return Ok(replacement);
        }
        let request = sql::requested(&tx, sql::RequestedParams { session: source })?
            .pop()
            .ok_or_else(|| {
                Error::Handoff(
                    "This chat has no requested handoff. Continue on its current plan.".into(),
                )
            })?;
        let source_row = sessions::sql::list(&tx)?
            .into_iter()
            .find(|row| row.id == source && !row.archived)
            .ok_or_else(|| {
                Error::Handoff("This chat is archived. Reopen it before trying to hand off.".into())
            })?;
        let project = crate::projects::lookup(
            &tx,
            source_row
                .project_id
                .as_deref()
                .ok_or(Error::ProjectMissing)?,
        )?;
        let replacement = uuid::Uuid::new_v4().to_string();
        let bootstrap = uuid::Uuid::new_v4().to_string();
        let children = sessions::sql::subagents(
            &tx,
            sessions::sql::SubagentsParams {
                root_session_id: source,
            },
        )?;
        let all = sessions::sql::list(&tx)?;
        let open = children
            .iter()
            .filter_map(|id| all.iter().find(|row| &row.id == id && !row.archived))
            .map(|child| format!("- {} ({})", child.name, child.id))
            .collect::<Vec<_>>();
        let list = if open.is_empty() {
            "None".into()
        } else {
            open.join("\n")
        };
        let path = transcript.unwrap_or("Unavailable");
        let text = format!(
            "BobLM transferred this chat from another provider. Read the summary, acknowledge receipt and end this turn. BobLM will release waiting input after this turn.\n\n{summary}\n\nSource chat: {} ({source})\nSource transcript: {path}\nOpen subagents:\n{list}",
            source_row.name,
        );
        let parent = source_row
            .parent_session_id
            .as_deref()
            .map(|id| sessions::ParentLink {
                parent_session_id: id,
                root_session_id: source_row.root_session_id.as_deref().unwrap_or(id),
                role: source_row.role.as_deref(),
            });
        let reply_to = sessions::sql::last_peer_sender(
            &tx,
            sessions::sql::LastPeerSenderParams { session: source },
        )?
        .pop()
        .flatten();
        sql::link(
            &tx,
            sql::LinkParams {
                source,
                replacement: &replacement,
                bootstrap: &bootstrap,
                reply_to: reply_to.as_deref(),
            },
        )?;
        sessions::insert_with_parent(
            &tx,
            &project,
            &sessions::NewSession {
                name: &source_row.name,
                id: &replacement,
                project_id: &project.id,
                agent: &request.agent,
                model: &request.model,
                effort: request.effort.as_deref(),
                speed: None,
                created_at: now,
            },
            true,
            parent,
            source_row.role.as_deref(),
            Some(&source_row.working_directory),
        )?;
        sessions::sql::set_account_key(
            &tx,
            sessions::sql::SetAccountKeyParams {
                id: &replacement,
                account_key: Some(&request.account_key),
            },
        )?;
        // The replacement inherits throwaway; the source keeps the normal handoff lifecycle.
        if source_row.throwaway {
            sessions::sql::set_throwaway(
                &tx,
                sessions::sql::SetThrowawayParams {
                    id: &replacement,
                    throwaway: true,
                },
            )?;
        }
        enqueue(&tx, &replacement, &bootstrap, "user", &text, now)?;
        let consumed = sql::reconcile_consumed(&tx, sql::ReconcileConsumedParams { source })?;
        for uuid in consumed {
            events::append(
                &tx,
                source,
                "delivery_changed",
                json!({
                    "uuid": uuid, "delivery_state": "started",
                }),
                now,
            )?;
        }
        let held = sql::pending(&tx, sql::PendingParams { source })?;
        let continue_without_input = held.is_empty();
        for (index, pending) in held.into_iter().enumerate() {
            let state = if pending.delivery_state == "rejected" {
                "rejected"
            } else {
                "queued"
            };
            sql::move_message(
                &tx,
                sql::MoveMessageParams {
                    uuid: &pending.uuid,
                    replacement: &replacement,
                    seq: index as i64 + 2,
                    delivery_state: state,
                    now,
                },
            )?;
            let mut payload: Value =
                serde_json::from_str(&pending.payload).map_err(std::io::Error::other)?;
            payload["delivery_state"] = state.into();
            events::append(&tx, &replacement, "message_appended", payload, now)?;
        }
        if continue_without_input {
            enqueue(
                &tx,
                &replacement,
                &uuid::Uuid::new_v4().to_string(),
                "user",
                "Continue any unfinished work described in the handoff summary. If the work is complete or you need an owner decision, report the current state.",
                now,
            )?;
        }
        crate::subagent_rounds::inherit_round(&tx, source, &replacement)?;
        sql::copy_difficulty(
            &tx,
            sql::CopyDifficultyParams {
                source: Some(source),
                replacement: &replacement,
            },
        )?;
        sql::move_attachments(
            &tx,
            sql::MoveAttachmentsParams {
                source,
                replacement: &replacement,
            },
        )?;
        sql::repoint_children(
            &tx,
            sql::RepointChildrenParams {
                source: Some(source),
                replacement: Some(&replacement),
            },
        )?;
        sql::repoint_reports(
            &tx,
            sql::RepointReportsParams {
                source,
                replacement: &replacement,
            },
        )?;
        sql::repoint_questions(
            &tx,
            sql::RepointQuestionsParams {
                source,
                replacement: &replacement,
            },
        )?;
        events::append(&tx, &replacement, "questions_changed", json!({}), now)?;
        sql::repoint_schedules(
            &tx,
            sql::RepointSchedulesParams {
                source,
                replacement: &replacement,
            },
        )?;
        sql::repoint_secrets(
            &tx,
            sql::RepointSecretsParams {
                source,
                replacement: &replacement,
            },
        )?;
        sql::repoint_nudges(
            &tx,
            sql::RepointNudgesParams {
                source,
                replacement: &replacement,
            },
        )?;
        sql::copy_nudge_preference(
            &tx,
            sql::CopyNudgePreferenceParams {
                enabled: source_row.idle_nudge_enabled,
                replacement: &replacement,
            },
        )?;
        sql::retire_instruction(
            &tx,
            sql::RetireInstructionParams {
                uuid: &request.instruction,
            },
        )?;
        sql::close_request(&tx, sql::CloseRequestParams { session: source })?;
        let payload = json!({ "replacementSessionId": replacement });
        events::append(&tx, source, "handed_off", payload.clone(), now)?;
        tx.commit()?;
        Ok(replacement)
    }
}

pub(crate) fn observe(
    tx: &Transaction<'_>,
    session: &str,
    payload: &Value,
    now: i64,
) -> Result<()> {
    match payload["type"].as_str() {
        Some("command_lifecycle") => {
            let (Some(uuid), Some(state)) =
                (payload["command_uuid"].as_str(), payload["state"].as_str())
            else {
                return Ok(());
            };
            if matches!(state, "started" | "completed") {
                sql::consume_instruction(tx, sql::ConsumeInstructionParams { session, uuid })?;
            }
            if state == "completed"
                && let Some(source) = sql::finish_bootstrap(
                    tx,
                    sql::FinishBootstrapParams {
                        session,
                        uuid,
                        now: Some(now),
                    },
                )?
                .pop()
            {
                sql::release_waiting(tx, sql::ReleaseWaitingParams { session, now })?;
                if !crate::deletions::sql::archived(
                    tx,
                    crate::deletions::sql::ArchivedParams { id: &source },
                )?
                .is_empty()
                {
                    sessions::set_one_archived(tx, &source, true)?;
                }
            }
        }
        Some("result")
            if sql::end_instruction_turn(tx, sql::EndInstructionTurnParams { session })? != 0
                || !sql::bootstrap(tx, sql::BootstrapParams { session })?.is_empty()
                || successor(tx, session)?.is_some() =>
        {
            sql::suppress_control_report(tx, sql::SuppressControlReportParams { session })?;
            sql::suppress_control_nudge(tx, sql::SuppressControlNudgeParams { session })?;
        }
        _ => {}
    }
    Ok(())
}
