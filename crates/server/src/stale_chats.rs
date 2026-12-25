//! The stale-chat check (ADR 0057): once a day it deletes subagents that sat archived or idle
//! for 48 hours, and flags top-level chats that sat archived or idle for seven days so the
//! owner can Keep or delete them.
use crate::app::{ApiError, App};
use std::sync::Arc;

fn millis(duration: std::time::Duration) -> i64 {
    i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}

/// What one run of the check did.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct StaleCheck {
    pub ran: bool,
    pub deleted: usize,
    pub flagged: usize,
}

impl App {
    /// Run the check when `STALE_CHAT_CHECK_INTERVAL` has passed since its durable last run, or
    /// when it has never run. The run is claimed before any work starts, so a restart or a
    /// second tick never repeats it, and a chat that could not be handled waits for the next run.
    pub(crate) async fn run_stale_chat_check(
        self: &Arc<Self>,
        now: i64,
    ) -> Result<StaleCheck, ApiError> {
        let store = self.store.clone();
        let interval = millis(boblm_tuning::STALE_CHAT_CHECK_INTERVAL);
        let due = tokio::task::spawn_blocking(move || store.claim_stale_check(now, interval))
            .await
            .map_err(ApiError::internal)??;
        if !due {
            return Ok(StaleCheck::default());
        }
        let store = self.store.clone();
        let candidates = tokio::task::spawn_blocking(move || store.reader()?.stale_candidates())
            .await
            .map_err(ApiError::internal)??;
        let subagent_cutoff = now.saturating_sub(millis(boblm_tuning::STALE_SUBAGENT_AGE));
        let chat_cutoff = now.saturating_sub(millis(boblm_tuning::STALE_CHAT_AGE));
        let mut result = StaleCheck {
            ran: true,
            ..StaleCheck::default()
        };
        for candidate in candidates {
            let cutoff = if candidate.subagent != 0 {
                subagent_cutoff
            } else {
                chat_cutoff
            };
            let skip = candidate.last_activity > cutoff
                || (candidate.subagent == 0 && (candidate.kept || candidate.review_flagged));
            if skip || !self.settled(&candidate.id, candidate.archived).await? {
                continue;
            }
            if candidate.subagent != 0 {
                if let Err(error) = crate::app::delete_chat(self, candidate.id.clone()).await {
                    eprintln!(
                        "The stale-chat check could not delete subagent {}: {error}. It will try again at the next run.",
                        boblm_protocol::client::shown(&candidate.id)
                    );
                    continue;
                }
                result.deleted += 1;
            } else {
                let store = self.store.clone();
                let id = candidate.id.clone();
                let flagged = tokio::task::spawn_blocking(move || store.flag_for_review(&id, now))
                    .await
                    .map_err(ApiError::internal)??;
                result.flagged += usize::from(flagged);
            }
        }
        Ok(result)
    }

    /// True when the chat can be acted on: it has no unanswered owner question, and an
    /// unarchived chat has nothing running, queued or waiting on a job.
    async fn settled(self: &Arc<Self>, id: &str, archived: bool) -> Result<bool, ApiError> {
        let store = self.store.clone();
        let chat = id.to_owned();
        let asked =
            tokio::task::spawn_blocking(move || store.reader()?.pending_question_count(&chat))
                .await
                .map_err(ApiError::internal)??;
        if asked > 0 {
            return Ok(false);
        }
        if archived {
            return Ok(true);
        }
        let Ok(handle) = self.handle(id).await else {
            return Ok(false);
        };
        match handle.status().await {
            Ok(status) => Ok(crate::subagent_lifetime::idle(&status)),
            Err(error) => {
                eprintln!(
                    "The stale-chat check could not read chat {}: {error}. It will try again at the next run.",
                    boblm_protocol::client::shown(id)
                );
                Ok(false)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use boblm_protocol::{Event, Priority};
    use boblm_runner::{Driver, DriverFactory};
    use boblm_store::{PeerSpawn, Session, Store};
    use serde_json::json;
    use std::io;

    struct Quiet;
    #[async_trait]
    impl Driver for Quiet {
        async fn send(&mut self, _: &str, _: &str, _: Option<Priority>) -> io::Result<()> {
            Ok(())
        }
        async fn next_event(&mut self) -> Option<Event> {
            std::future::pending().await
        }
        async fn configure(&mut self, _: &str, _: Option<&str>, _: Option<&str>) -> io::Result<()> {
            Ok(())
        }
        async fn abort(&mut self) -> io::Result<()> {
            Ok(())
        }
        async fn shutdown(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    struct Factory;
    #[async_trait]
    impl DriverFactory for Factory {
        async fn spawn(&self, _: &Session) -> io::Result<Box<dyn Driver>> {
            Ok(Box::new(Quiet))
        }
    }

    const HOUR: i64 = 60 * 60 * 1000;
    const SUBAGENT_AGE: i64 = 48 * HOUR;
    const CHAT_AGE: i64 = 7 * 24 * HOUR;
    const BASE: i64 = 1_800_000_000_000;

    struct Harness {
        _temp: tempfile::TempDir,
        store: Store,
        app: Arc<App>,
        project: String,
    }
    impl Harness {
        async fn new(subagents: &[(&str, i64)]) -> Self {
            let temp = tempfile::tempdir().unwrap();
            let store = Store::open(temp.path().join("stale.sqlite")).unwrap();
            store.create_session("root", "/fake", 1).unwrap();
            let project = store
                .reader()
                .unwrap()
                .sessions()
                .unwrap()
                .into_iter()
                .find(|session| session.id == "root")
                .and_then(|session| session.project_id)
                .unwrap();
            // The app registers a runner for every chat it finds when it opens, which a
            // deletion needs, so the chats are seeded first.
            let mut harness = Self {
                _temp: temp,
                store: store.clone(),
                app: App::open(store.clone(), Arc::new(Factory), "stale-chat-token".into())
                    .await
                    .unwrap(),
                project,
            };
            harness.activity("root", BASE);
            for (id, at) in subagents {
                harness.subagent(id, *at);
            }
            harness.app.shutdown().await.unwrap();
            harness.app = App::open(store, Arc::new(Factory), "stale-chat-token".into())
                .await
                .unwrap();
            harness
        }
        /// A subagent of `root` whose latest activity is `at`, with nothing queued.
        fn subagent(&self, id: &str, at: i64) {
            self.store
                .spawn_peer(PeerSpawn {
                    request_id: id.into(),
                    caller: "root".into(),
                    arguments: format!(r#"{{"id":"{id}"}}"#),
                    project_id: self.project.clone(),
                    agent: "claude".into(),
                    model: "sonnet".into(),
                    effort: "high".into(),
                    speed: None,
                    title: id.into(),
                    content: "work".into(),
                    created_at: 2,
                    parent_session_id: Some("root".into()),
                    root_session_id: Some("root".into()),
                    role: Some("implementer".into()),
                    resolved: None,
                    working_directory: None,
                    account_key: None,
                    throwaway: false,
                })
                .unwrap();
            self.store.transition(id, "queued", "started").unwrap();
            self.activity(id, at);
        }
        fn activity(&self, id: &str, at: i64) {
            self.store
                .record_event(
                    id,
                    "agent_event",
                    json!({"type":"assistant","message":{"content":[{"type":"text","text":"x"}]}}),
                    at,
                )
                .unwrap();
        }
        fn last_activity(&self, id: &str) -> i64 {
            self.store
                .reader()
                .unwrap()
                .stale_candidates()
                .unwrap()
                .into_iter()
                .find(|c| c.id == id)
                .unwrap()
                .last_activity
        }
        fn deleted(&self, id: &str) -> bool {
            self.store.reader().unwrap().session_deleted(id).unwrap()
        }
        fn flagged(&self, id: &str) -> bool {
            self.store
                .reader()
                .unwrap()
                .sessions()
                .unwrap()
                .into_iter()
                .find(|s| s.id == id)
                .unwrap()
                .review_flagged
        }
    }

    #[tokio::test(start_paused = true)]
    async fn an_idle_subagent_is_deleted_at_48_hours_and_not_a_moment_before() {
        let early = Harness::new(&[("10000000-0000-4000-8000-000000000001", BASE)]).await;
        let check = early
            .app
            .run_stale_chat_check(BASE + SUBAGENT_AGE - 1)
            .await
            .unwrap();
        assert_eq!((check.ran, check.deleted), (true, 0));
        assert!(!early.deleted("10000000-0000-4000-8000-000000000001"));
        early.app.shutdown().await.unwrap();

        let due = Harness::new(&[("10000000-0000-4000-8000-000000000002", BASE)]).await;
        let check = due
            .app
            .run_stale_chat_check(BASE + SUBAGENT_AGE)
            .await
            .unwrap();
        assert_eq!(check.deleted, 1);
        assert!(due.deleted("10000000-0000-4000-8000-000000000002"));
        assert!(!due.deleted("root"), "the root is never deleted");
        due.app.shutdown().await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn an_archived_subagent_is_deleted_by_the_same_rule() {
        let h = Harness::new(&[("10000000-0000-4000-8000-000000000003", BASE)]).await;
        h.store
            .set_archived("10000000-0000-4000-8000-000000000003", true)
            .unwrap();
        let archived_at = h.last_activity("10000000-0000-4000-8000-000000000003");
        let check = h
            .app
            .run_stale_chat_check(archived_at + SUBAGENT_AGE - 1)
            .await
            .unwrap();
        assert_eq!(check.deleted, 0);
        assert!(!h.deleted("10000000-0000-4000-8000-000000000003"));
        h.app.shutdown().await.unwrap();

        let h = Harness::new(&[("10000000-0000-4000-8000-000000000003", BASE)]).await;
        h.store
            .set_archived("10000000-0000-4000-8000-000000000003", true)
            .unwrap();
        let archived_at = h.last_activity("10000000-0000-4000-8000-000000000003");
        let check = h
            .app
            .run_stale_chat_check(archived_at + SUBAGENT_AGE)
            .await
            .unwrap();
        assert_eq!(check.deleted, 1);
        assert!(h.deleted("10000000-0000-4000-8000-000000000003"));
        h.app.shutdown().await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn a_subagent_reused_inside_the_window_survives() {
        let h = Harness::new(&[("10000000-0000-4000-8000-000000000004", BASE)]).await;
        h.activity(
            "10000000-0000-4000-8000-000000000004",
            BASE + SUBAGENT_AGE - HOUR,
        );
        let last = h.last_activity("10000000-0000-4000-8000-000000000004");
        let check = h
            .app
            .run_stale_chat_check(last + SUBAGENT_AGE - 1)
            .await
            .unwrap();
        assert_eq!(check.deleted, 0);
        assert!(!h.deleted("10000000-0000-4000-8000-000000000004"));
        h.app.shutdown().await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn a_subagent_with_queued_input_or_an_open_question_is_left_alone() {
        let h = Harness::new(&[
            ("10000000-0000-4000-8000-000000000005", BASE),
            ("10000000-0000-4000-8000-000000000006", BASE),
        ])
        .await;
        h.app
            .handle("10000000-0000-4000-8000-000000000005")
            .await
            .unwrap()
            .send("00000000-0000-4000-8000-000000000001", "still working")
            .await
            .unwrap();
        h.store
            .ask(
                "20000000-0000-4000-8000-000000000001",
                "10000000-0000-4000-8000-000000000006",
                "Which way?",
                &[],
                BASE,
            )
            .unwrap();
        let now = h
            .last_activity("10000000-0000-4000-8000-000000000005")
            .max(h.last_activity("10000000-0000-4000-8000-000000000006"))
            + SUBAGENT_AGE;
        let check = h.app.run_stale_chat_check(now).await.unwrap();
        assert_eq!(check.deleted, 0);
        assert!(
            !h.deleted("10000000-0000-4000-8000-000000000005")
                && !h.deleted("10000000-0000-4000-8000-000000000006")
        );
        h.app.shutdown().await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn a_top_level_chat_is_flagged_at_seven_days_and_never_deleted() {
        let early = Harness::new(&[]).await;
        let check = early
            .app
            .run_stale_chat_check(BASE + CHAT_AGE - 1)
            .await
            .unwrap();
        assert_eq!(check.flagged, 0);
        assert!(!early.flagged("root"));
        early.app.shutdown().await.unwrap();

        let due =
            Harness::new(&[("10000000-0000-4000-8000-000000000007", BASE + 6 * 24 * HOUR)]).await;
        let check = due.app.run_stale_chat_check(BASE + CHAT_AGE).await.unwrap();
        assert_eq!((check.flagged, check.deleted), (1, 0));
        assert!(due.flagged("root"));
        assert!(
            !due.flagged("10000000-0000-4000-8000-000000000007"),
            "a subagent is never flagged"
        );
        assert!(!due.deleted("root"));
        due.app.shutdown().await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn an_archived_top_level_chat_is_flagged_seven_days_after_it_was_archived() {
        let h = Harness::new(&[]).await;
        h.store.set_archived("root", true).unwrap();
        let archived_at = h.last_activity("root");
        let check = h
            .app
            .run_stale_chat_check(archived_at + CHAT_AGE - 1)
            .await
            .unwrap();
        assert_eq!(check.flagged, 0);
        let check = h
            .app
            .run_stale_chat_check(archived_at + CHAT_AGE - 1 + 24 * HOUR)
            .await
            .unwrap();
        assert_eq!(check.flagged, 1);
        assert!(h.flagged("root"));
        h.app.shutdown().await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn a_kept_chat_is_not_flagged_until_it_is_unkept() {
        let h = Harness::new(&[]).await;
        assert!(h.store.set_kept("root", true, BASE).unwrap());
        let check = h
            .app
            .run_stale_chat_check(BASE + CHAT_AGE + 100 * HOUR)
            .await
            .unwrap();
        assert_eq!(check.flagged, 0);
        assert!(!h.flagged("root"));
        assert!(h.store.set_kept("root", false, BASE).unwrap());
        let check = h
            .app
            .run_stale_chat_check(BASE + CHAT_AGE + 130 * HOUR)
            .await
            .unwrap();
        assert_eq!(check.flagged, 1);
        assert!(h.flagged("root"));
        h.app.shutdown().await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn a_top_level_chat_with_an_open_question_is_not_flagged() {
        let h = Harness::new(&[]).await;
        h.store
            .ask(
                "20000000-0000-4000-8000-000000000002",
                "root",
                "Which way?",
                &[],
                BASE,
            )
            .unwrap();
        let check = h
            .app
            .run_stale_chat_check(h.last_activity("root") + CHAT_AGE)
            .await
            .unwrap();
        assert_eq!(check.flagged, 0);
        h.app.shutdown().await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn the_check_runs_once_per_interval_even_across_a_restart() {
        let h = Harness::new(&[("10000000-0000-4000-8000-000000000008", BASE)]).await;
        let first = BASE + SUBAGENT_AGE;
        assert!(h.app.run_stale_chat_check(first).await.unwrap().ran);
        h.subagent("10000000-0000-4000-8000-000000000009", BASE);
        let day = millis(boblm_tuning::STALE_CHAT_CHECK_INTERVAL);
        let again = h.app.run_stale_chat_check(first + day - 1).await.unwrap();
        assert!(!again.ran, "a second tick inside the interval does nothing");
        assert!(!h.deleted("10000000-0000-4000-8000-000000000009"));
        h.app.shutdown().await.unwrap();

        // A restart reopens the same database and still waits out the interval.
        let reopened = App::open(
            h.store.clone(),
            Arc::new(Factory),
            "stale-chat-token".into(),
        )
        .await
        .unwrap();
        assert!(
            !reopened
                .run_stale_chat_check(first + day - 1)
                .await
                .unwrap()
                .ran
        );
        let next = reopened.run_stale_chat_check(first + day).await.unwrap();
        assert!(next.ran);
        assert_eq!(next.deleted, 1);
        assert!(h.deleted("10000000-0000-4000-8000-000000000009"));
        reopened.shutdown().await.unwrap();
    }
}
