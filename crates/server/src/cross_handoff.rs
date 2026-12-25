use crate::app::{ApiError, App};
use boblm_store::{HandoffDestination, Session, Store};
use boblm_tuning::{claude_accounts::PlanAccount, *};
use std::{path::Path, sync::Arc};

/// A handoff needs a measured, unexpired window with enough weekly allowance.
fn has_room(account: &PlanAccount, now: i64) -> bool {
    account.resets_at.is_some_and(|reset| reset > now)
        && account.used_percent.is_some()
        && account.available(now)
}

pub(crate) fn destination(
    store: &Store,
    session: &Session,
    enabled: &[&'static str],
    now: i64,
    active: bool,
) -> Result<Option<HandoffDestination>, String> {
    if session.archived || session.role.as_deref() == Some("reviewer") {
        return Ok(None);
    }
    // A chat started on an explicit account stays there (ADR 0058).
    if store
        .reader()
        .and_then(|reader| reader.is_account_pinned(&session.id))
        .map_err(|error| error.to_string())?
    {
        return Ok(None);
    }
    let (source, model) = match (session.agent.as_str(), session.model.as_str()) {
        ("claude", MODEL_OPUS) => (CLAUDE_ACCOUNT_KEY_PLAN_A, MODEL_GPT_6_3_ASTRA),
        ("claude", MODEL_SONNET) => (CLAUDE_ACCOUNT_KEY_PLAN_A, MODEL_GPT_6_2_SOL),
        ("claude", MODEL_HAIKU) => (CLAUDE_ACCOUNT_KEY_PLAN_A, MODEL_GPT_6_LUNA),
        ("codex", MODEL_GPT_6_3_ASTRA) => (CODEX_ACCOUNT_KEY_PLAN, MODEL_OPUS),
        ("codex", MODEL_GPT_6_2_SOL) => (CODEX_ACCOUNT_KEY_PLAN, MODEL_SONNET),
        ("codex", MODEL_GPT_6_LUNA) => (CODEX_ACCOUNT_KEY_PLAN, MODEL_HAIKU),
        _ => return Ok(None),
    };
    let source = session.account_key.as_deref().unwrap_or(source);
    let claude = session.agent == "claude";
    if (claude && !enabled.contains(&source))
        || (!claude
            && (source != CODEX_ACCOUNT_KEY_PLAN
                || session.account_id.as_deref() == Some(CODEX_API_ACCOUNT_ID)))
    {
        return Ok(None);
    }
    let reader = store.reader().map_err(|error| error.to_string())?;
    let mut accounts = crate::claude_account::plan_accounts(store, enabled)?;
    let codex_id =
        boblm_codex_driver::account::account_id_for_key(CODEX_ACCOUNT_KEY_PLAN).or_else(|| {
            let sessions = reader.sessions().ok()?;
            sessions.into_iter().rev().find_map(|chat| {
                (chat.agent == "codex"
                    && chat
                        .account_key
                        .as_deref()
                        .unwrap_or(CODEX_ACCOUNT_KEY_PLAN)
                        == CODEX_ACCOUNT_KEY_PLAN)
                    .then_some(chat.account_id)
                    .flatten()
            })
        });
    let codex = codex_id
        .as_deref()
        .map(|id| reader.account_usage("codex", id))
        .transpose()
        .map_err(|error| error.to_string())?
        .flatten();
    let codex_weekly = codex.as_ref().and_then(|usage| usage.weekly.as_ref());
    accounts.push(PlanAccount {
        key: CODEX_ACCOUNT_KEY_PLAN,
        used_percent: codex_weekly.map(|reading| reading.used_percent),
        resets_at: codex_weekly.and_then(|reading| reading.resets_at),
        exhausted_until: None,
    });
    let excluded = reader
        .claude_account_handoffs(&session.id)
        .map_err(|error| error.to_string())?;
    let codex_available = CODEX_PLAN_ROUTING_ENABLED
        && !codex
            .as_ref()
            .and_then(|usage| usage.five_hour.as_ref())
            .is_some_and(|reading| {
                reading.resets_at.is_none_or(|reset| reset > now)
                    && reading.used_percent >= CODEX_PLAN_MAX_FIVE_HOUR_PERCENT
            });
    let Some((target, source_reset)) =
        choose_destination(&accounts, source, &excluded, codex_available, now, active)
    else {
        return Ok(None);
    };
    let Some(spec) = MODELS.iter().find(|spec| spec.id == model) else {
        return Ok(None);
    };
    let effort = session
        .effort
        .as_deref()
        .filter(|effort| spec.efforts.contains(effort))
        .or_else(|| {
            spec.efforts
                .contains(&DEFAULT_EFFORT)
                .then_some(DEFAULT_EFFORT)
        });
    Ok(Some(HandoffDestination {
        source_reset,
        agent: spec.agent.into(),
        model: model.into(),
        effort: effort.map(str::to_owned),
        account_key: target.into(),
    }))
}

fn choose_destination(
    accounts: &[PlanAccount],
    source: &str,
    excluded: &[(String, i64)],
    codex_available: bool,
    now: i64,
    active: bool,
) -> Option<(&'static str, i64)> {
    let claude = source != CODEX_ACCOUNT_KEY_PLAN;
    let source_window = accounts.iter().find(|account| account.key == source)?;
    let source_reset = source_window.resets_at.filter(|reset| *reset > now)?;
    if !source_window.used_percent.is_some_and(|used| {
        used.is_finite()
            && used >= 100.0 - CLAUDE_ACCOUNT_CUTOFF_PERCENT
            && (used < 100.0 || active)
    }) {
        return None;
    }
    if claude
        && accounts.iter().any(|account| {
            account.key != CODEX_ACCOUNT_KEY_PLAN
                && account.key != source
                && !account.run_out(now)
                && !excluded
                    .iter()
                    .any(|(key, until)| key == account.key && *until > now)
        })
    {
        return None;
    }
    let target = accounts
        .iter()
        .filter(|account| {
            if claude {
                account.key == CODEX_ACCOUNT_KEY_PLAN && codex_available
            } else {
                account.key != CODEX_ACCOUNT_KEY_PLAN
            }
        })
        .filter(|account| has_room(account, now))
        .min_by_key(|account| account.resets_at)?;
    Some((target.key, source_reset))
}

fn source_transcript(database: &Path, session: &Session) -> Option<String> {
    let id = session.agent_session_id.as_deref()?;
    let path = if session.agent == "codex" {
        let home = session
            .account_key
            .as_deref()
            .and_then(boblm_codex_driver::account::home_for_key)
            .or_else(boblm_codex_driver::account::home_dir)?;
        crate::subagent_history::codex_meta(&home.join("sessions"), id)
            .ok()?
            .0
    } else {
        let root = crate::claude_account::home(
            database.parent()?,
            session
                .account_key
                .as_deref()
                .unwrap_or(CLAUDE_ACCOUNT_KEY_PLAN_A),
        )
        .ok()?
        .join("projects");
        crate::subagent_history::claude_root_path(&root, id)?
    };
    Some(path.to_string_lossy().into_owned())
}

impl App {
    pub(crate) async fn complete_handoff(
        &self,
        caller: &str,
        summary: String,
    ) -> Result<String, String> {
        let source = caller.to_owned();
        let (previous, transcript) = self
            .blocking("read this chat's handoff", move |store| {
                let reader = store.reader()?;
                if let Some(previous) = reader.handoff_successor(&source)? {
                    return Ok((Some(previous), None));
                }
                let session = reader.sessions()?.into_iter().find(|row| row.id == source);
                let transcript = session
                    .as_ref()
                    .and_then(|row| source_transcript(store.path(), row));
                Ok((None, transcript))
            })
            .await?;
        let replacement = match previous {
            Some(id) => id,
            None => self
                .handle(caller)
                .await
                .map_err(|error| error.to_string())?
                .finish_handoff(summary, transcript)
                .await
                .map_err(|error| error.to_string())?,
        };
        let target = self
            .delivery_target(&replacement)
            .await
            .map_err(|error| error.to_string())?;
        self.ensure_handoff_runner(&target).await.map_err(|error| format!(
            "BobLM saved the handoff to {replacement}, but its runner is unavailable ({error}). BobLM will try to attach again."
        ))?;
        Ok(replacement)
    }

    pub(crate) async fn settle_handoffs(self: &Arc<Self>, now: i64) -> Result<(), ApiError> {
        let cutoff = now.saturating_sub(
            i64::try_from(HANDOFF_SOURCE_DELETE_AFTER.as_millis()).unwrap_or(i64::MAX),
        );
        let (replacements, sources) = self
            .blocking("read pending handoff work", move |store| {
                let reader = store.reader()?;
                Ok((
                    reader.starting_replacements()?,
                    reader.handoff_sources_due(cutoff)?,
                ))
            })
            .await
            .map_err(ApiError::internal)?;
        for id in replacements {
            if let Err(error) = self.ensure_handoff_runner(&id).await {
                eprintln!(
                    "BobLM could not attach handoff replacement {id}: {error}. It will try again on the next scheduler tick.",
                    error = boblm_protocol::client::cause(&error)
                );
            }
        }
        for id in sources {
            if let Err(error) = crate::app::delete_chat(self, id).await {
                eprintln!(
                    "BobLM could not delete an archived handoff source: {error}. It will try again on the next scheduler tick.",
                    error = boblm_protocol::client::cause(&error)
                );
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoProvider;

    #[async_trait::async_trait]
    impl boblm_runner::DriverFactory for NoProvider {
        async fn spawn(&self, _: &Session) -> std::io::Result<Box<dyn boblm_runner::Driver>> {
            panic!("pruning a handoff source must not start a provider");
        }
    }

    #[tokio::test]
    async fn cross_provider_handoff_prunes_a_source_seven_days_after_the_bootstrap_receipt() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("prune.sqlite")).unwrap();
        store.create_session("source", "/", 1).unwrap();
        store
            .request_cross_handoff(
                "source",
                &HandoffDestination {
                    source_reset: 30,
                    agent: "codex".into(),
                    model: MODEL_GPT_6_3_ASTRA.into(),
                    effort: Some("high".into()),
                    account_key: CODEX_ACCOUNT_KEY_PLAN.into(),
                },
                2,
            )
            .unwrap();
        let replacement = store
            .finish_cross_handoff("source", "Summary", None, 3)
            .unwrap();
        let bootstrap = store
            .reader()
            .unwrap()
            .outstanding_messages(&replacement)
            .unwrap()
            .remove(0);
        store
            .record_event(
                &replacement,
                "agent_event",
                serde_json::json!({
                    "type":"command_lifecycle","command_uuid":bootstrap.uuid,"state":"completed",
                }),
                4,
            )
            .unwrap();
        let app = App::open(
            store.clone(),
            Arc::new(NoProvider),
            "prune-fixture-token".into(),
        )
        .await
        .unwrap();
        let due = 4 + HANDOFF_SOURCE_DELETE_AFTER.as_millis() as i64;
        app.settle_handoffs(due - 1).await.unwrap();
        assert!(!store.reader().unwrap().session_deleted("source").unwrap());
        app.settle_handoffs(due).await.unwrap();
        let reader = store.reader().unwrap();
        assert!(reader.session_deleted("source").unwrap());
        assert_eq!(reader.delivery_target("source").unwrap(), replacement);
        app.shutdown().await.unwrap();
    }

    #[test]
    fn cross_provider_handoff_requires_current_headroom_and_prefers_same_provider() {
        let now = 100;
        let account = |key, used, reset| PlanAccount {
            key,
            used_percent: Some(used),
            resets_at: Some(reset),
            exhausted_until: None,
        };
        let claude = account(CLAUDE_ACCOUNT_KEY_PLAN_A, 98.0, 150);
        let codex = account(CODEX_ACCOUNT_KEY_PLAN, 97.0, 180);
        let mut accounts = vec![claude.clone(), codex];
        assert_eq!(
            choose_destination(&accounts, claude.key, &[], true, now, false),
            Some((CODEX_ACCOUNT_KEY_PLAN, 150))
        );
        accounts[1].used_percent = Some(98.0);
        assert_eq!(
            choose_destination(&accounts, claude.key, &[], true, now, false),
            None
        );
        accounts[1].used_percent = Some(30.0);
        accounts[1].resets_at = Some(now);
        assert_eq!(
            choose_destination(&accounts, claude.key, &[], true, now, false),
            None
        );
        accounts[1].resets_at = Some(180);
        accounts.push(account(CLAUDE_ACCOUNT_KEY_PLAN_B, 99.9, 200));
        assert_eq!(
            choose_destination(&accounts, claude.key, &[], true, now, false),
            None
        );
        accounts[2].used_percent = Some(100.0);
        accounts[0].used_percent = Some(100.0);
        assert_eq!(
            choose_destination(&accounts, claude.key, &[], true, now, false),
            None
        );
        assert_eq!(
            choose_destination(&accounts, claude.key, &[], true, now, true),
            Some((CODEX_ACCOUNT_KEY_PLAN, 150))
        );
        accounts[0].used_percent = Some(10.0);
        accounts[1].used_percent = Some(98.0);
        assert_eq!(
            choose_destination(&accounts, CODEX_ACCOUNT_KEY_PLAN, &[], true, now, false),
            Some((CLAUDE_ACCOUNT_KEY_PLAN_A, 180))
        );
    }
}
