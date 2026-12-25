use boblm_store::{HandoffDestination, NewMessage, Store};

#[test]
fn cross_provider_cutover_keeps_the_receipt_and_moves_only_unconsumed_input() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("boblm.db")).unwrap();
    store.create_session("source", "/", 1).unwrap();
    for (id, state) in [
        ("consumed", "started"),
        ("sent", "dispatching"),
        ("held", "queued"),
    ] {
        store
            .append(NewMessage {
                uuid: id,
                session: "source",
                role: "user",
                content: id,
                delivery_state: state,
                created_at: 2,
            })
            .unwrap();
    }
    store
        .request_cross_handoff(
            "source",
            &HandoffDestination {
                source_reset: 10,
                agent: "codex".into(),
                model: "gpt-6.3-astra".into(),
                effort: Some("high".into()),
                account_key: "codex-plan".into(),
            },
            3,
        )
        .unwrap();
    assert!(store.expire_stale("source", 40, 20).unwrap().is_empty());
    let replacement = store
        .finish_cross_handoff("source", "Summary", Some("/tmp/history.jsonl"), 4)
        .unwrap();
    assert_eq!(
        store
            .finish_cross_handoff("source", "Retry", None, 5)
            .unwrap(),
        replacement
    );
    let reader = store.reader().unwrap();
    assert_eq!(reader.delivery_target("source").unwrap(), replacement);
    assert_eq!(
        reader.message("consumed").unwrap().unwrap().session,
        "source"
    );
    let queued = reader.outstanding_messages(&replacement).unwrap();
    assert!(queued[0].content.contains("Summary"));
    assert!(queued[0].content.contains("/tmp/history.jsonl"));
    assert_eq!(
        queued[1..]
            .iter()
            .map(|row| (row.uuid.as_str(), row.delivery_state.as_str()))
            .collect::<Vec<_>>(),
        [("sent", "queued"), ("held", "queued")]
    );
}

fn route(agent: &str, reset: i64) -> HandoffDestination {
    let (model, account) = if agent == "codex" {
        (
            boblm_tuning::MODEL_GPT_6_2_SOL,
            boblm_tuning::CODEX_ACCOUNT_KEY_PLAN,
        )
    } else {
        (
            boblm_tuning::MODEL_SONNET,
            boblm_tuning::CLAUDE_ACCOUNT_KEY_PLAN_A,
        )
    };
    HandoffDestination {
        source_reset: reset,
        agent: agent.into(),
        model: model.into(),
        effort: Some("high".into()),
        account_key: account.into(),
    }
}

#[test]
fn a_rejected_message_is_retryable_in_the_replacement() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("boblm.db")).unwrap();
    store.create_session("source", "/", 1).unwrap();
    for (uuid, state) in [
        ("refused", "dispatching"),
        ("uncertain", "uncertain"),
        ("stale", "queued"),
    ] {
        store
            .append(NewMessage {
                uuid,
                session: "source",
                role: "user",
                content: uuid,
                delivery_state: state,
                created_at: if uuid == "stale" { 1 } else { 2 },
            })
            .unwrap();
    }
    store.expire_stale("source", 4, 1).unwrap();
    store.reject("refused", Some(2)).unwrap();
    store
        .transition("refused", "queued", "dispatching")
        .unwrap();
    store.reject("refused", None).unwrap();
    assert!(
        store
            .request_cross_handoff("source", &route("codex", 19), 4)
            .unwrap()
    );
    store.fail_cross_handoff("source", 5).unwrap();
    assert!(
        store
            .request_cross_handoff("source", &route("codex", 20), 5)
            .unwrap()
    );
    let replacement = store
        .finish_cross_handoff("source", "Summary", None, 6)
        .unwrap();
    let reader = store.reader().unwrap();
    let pending = reader.outstanding_messages(&replacement).unwrap();
    assert_eq!(
        pending
            .iter()
            .skip(1)
            .map(|input| (input.uuid.as_str(), input.delivery_state.as_str()))
            .collect::<Vec<_>>(),
        [("refused", "rejected"), ("uncertain", "queued")],
    );
    assert_eq!(pending[1].retry_count, 2);
    let stale = reader.message("stale").unwrap().unwrap();
    assert_eq!(
        (stale.session.as_str(), stale.delivery_state.as_str()),
        ("source", "expired")
    );
    assert!(
        matches!(store.queue_retry("source", "refused"), Err(boblm_store::Error::ChatMoved(target)) if target == replacement)
    );
    store.queue_retry(&replacement, "refused").unwrap();
    let retried = reader.message("refused").unwrap().unwrap();
    assert!(
        retried.created_at > 6,
        "an explicit Retry starts a fresh queue window"
    );
    assert_eq!(
        (retried.session, retried.delivery_state, retried.retry_count),
        (replacement, "queued".into(), 0)
    );
}

fn acknowledge_bootstrap(store: &Store, id: &str, now: i64) {
    let bootstrap = store
        .reader()
        .unwrap()
        .outstanding_messages(id)
        .unwrap()
        .remove(0);
    store
        .record_event(
            id,
            "agent_event",
            serde_json::json!({
                "type": "command_lifecycle", "command_uuid": bootstrap.uuid, "state": "completed",
            }),
            now,
        )
        .unwrap();
}

#[test]
fn cross_provider_parent_and_child_cut_over_concurrently_and_forward_after_pruning() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("boblm.db");
    let store = Store::open(&db).unwrap();
    store.create_session("parent", "/tmp", 1).unwrap();
    let project = store
        .reader()
        .unwrap()
        .sessions()
        .unwrap()
        .remove(0)
        .project_id
        .unwrap();
    store
        .spawn_peer(boblm_store::PeerSpawn {
            request_id: "child".into(),
            caller: "parent".into(),
            project_id: project,
            agent: "codex".into(),
            account_key: Some(boblm_tuning::CODEX_ACCOUNT_KEY_PLAN.into()),
            model: boblm_tuning::MODEL_GPT_6_2_SOL.into(),
            effort: "high".into(),
            speed: None,
            role: Some("implementer".into()),
            resolved: None,
            arguments: r#"{"difficulty":"hard"}"#.into(),
            title: "Worker".into(),
            content: "work".into(),
            created_at: 2,
            parent_session_id: Some("parent".into()),
            root_session_id: Some("parent".into()),
            working_directory: Some("/tmp/elsewhere".into()),
            throwaway: false,
            account_pinned: false,
        })
        .unwrap();
    store.transition("child", "queued", "started").unwrap();
    store
        .record_event(
            "child",
            "agent_event",
            serde_json::json!({"type":"result","subtype":"success"}),
            3,
        )
        .unwrap();
    store
        .ask("open-question", "parent", "Which option?", &[], 3)
        .unwrap();
    store
        .create_schedule(
            boblm_store::NewSchedule {
                id: "schedule",
                session: "parent",
                prompt: "Check in",
                arguments: "{}",
                interval_ms: None,
                next_run_at: 50,
                ends_at: None,
                max_runs: None,
                created_at: 3,
            },
            10,
        )
        .unwrap();

    assert!(
        store
            .request_cross_handoff("parent", &route("codex", 50), 4)
            .unwrap()
    );
    assert!(
        store
            .request_cross_handoff("child", &route("claude", 50), 4)
            .unwrap()
    );
    let writer = Store::open(&db).unwrap();
    let start = std::sync::Barrier::new(2);
    let (parent, child) = std::thread::scope(|scope| {
        let parent = scope.spawn(|| {
            start.wait();
            writer
                .finish_cross_handoff("parent", "Parent summary", None, 5)
                .unwrap()
        });
        start.wait();
        let child = store
            .finish_cross_handoff("child", "Child summary", None, 5)
            .unwrap();
        (parent.join().unwrap(), child)
    });
    let reader = store.reader().unwrap();
    let sessions = reader.sessions().unwrap();
    let successor = sessions.iter().find(|row| row.id == child).unwrap();
    assert_eq!(
        successor.parent_session_id.as_deref(),
        Some(parent.as_str())
    );
    assert_eq!(successor.root_session_id.as_deref(), Some(parent.as_str()));
    assert_eq!(successor.working_directory, "/tmp/elsewhere");
    assert_eq!(
        reader.question("open-question").unwrap().unwrap().session,
        parent
    );
    assert_eq!(
        reader.schedule("schedule").unwrap().unwrap().session,
        parent
    );
    assert_eq!(
        reader.last_peer_sender(&child).unwrap().as_deref(),
        Some("parent")
    );
    let reports = reader.due_subagent_reports(50).unwrap();
    assert_eq!(reports[0].parent_session, parent);
    acknowledge_bootstrap(&store, &parent, 10);
    acknowledge_bootstrap(&store, &child, 10);
    assert!(reader.handoff_sources_due(9).unwrap().is_empty());
    assert_eq!(reader.handoff_sources_due(10).unwrap().len(), 2);
    store.delete_session("parent").unwrap();
    store.delete_session("child").unwrap();
    assert!(!reader.session_deleted(&child).unwrap());

    assert!(
        store
            .request_cross_handoff(&parent, &route("claude", 100), 20)
            .unwrap()
    );
    let last = store
        .finish_cross_handoff(&parent, "Next summary", None, 21)
        .unwrap();
    assert_eq!(reader.delivery_target("parent").unwrap(), last);
    let message = NewMessage {
        uuid: "late-result",
        session: "parent",
        role: "user",
        content: "Child's result",
        delivery_state: "queued",
        created_at: 22,
    };
    assert!(
        matches!(store.append(NewMessage { ..message }), Err(boblm_store::Error::ChatMoved(id)) if id == last)
    );
    assert!(
        store
            .append(NewMessage {
                session: &last,
                ..message
            })
            .unwrap()
    );
    assert_eq!(
        reader.message("late-result").unwrap().unwrap().session,
        last
    );
    assert_eq!(
        reader
            .sessions()
            .unwrap()
            .into_iter()
            .find(|row| row.id == child)
            .unwrap()
            .parent_session_id
            .unwrap(),
        last
    );
}

#[test]
fn cross_provider_replacement_is_exempt_from_the_open_chat_cap() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("boblm.db")).unwrap();
    store.create_session("source", "/tmp", 1).unwrap();
    let project = store
        .reader()
        .unwrap()
        .sessions()
        .unwrap()
        .remove(0)
        .project_id
        .unwrap();
    for index in 0..boblm_tuning::MAX_OPEN_CODEX_PLAN_AGENTS {
        store
            .create_session_on_account(
                boblm_store::NewSession {
                    id: &format!("existing-{index}"),
                    project_id: &project,
                    name: "Existing Codex",
                    agent: "codex",
                    model: boblm_tuning::MODEL_GPT_6_2_SOL,
                    effort: None,
                    speed: None,
                    created_at: 2,
                },
                Some(boblm_tuning::CODEX_ACCOUNT_KEY_PLAN),
            )
            .unwrap();
    }
    store
        .request_cross_handoff("source", &route("codex", 50), 3)
        .unwrap();
    let id = store
        .finish_cross_handoff("source", "Summary", None, 4)
        .unwrap();
    assert_eq!(
        store
            .reader()
            .unwrap()
            .sessions()
            .unwrap()
            .into_iter()
            .find(|row| row.id == id)
            .unwrap()
            .agent,
        "codex"
    );
}

#[test]
fn a_handoff_completes_and_its_source_is_uncounted_when_the_archive_is_full() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("boblm.db")).unwrap();
    store.create_session("source", "/tmp", 1).unwrap();
    for index in 0..boblm_tuning::ARCHIVED_CHAT_LIMIT {
        let id = format!("filler-{index}");
        store.create_session(&id, "/tmp", 1).unwrap();
        store.set_archived(&id, true).unwrap();
    }
    store
        .request_cross_handoff("source", &route("codex", 50), 3)
        .unwrap();
    let replacement = store
        .finish_cross_handoff("source", "Summary", None, 4)
        .unwrap();
    acknowledge_bootstrap(&store, &replacement, 5);
    let sessions = store.reader().unwrap().sessions().unwrap();
    assert!(
        sessions
            .iter()
            .find(|row| row.id == "source")
            .unwrap()
            .archived,
        "the handoff archived its source even though the archive was full"
    );
    // The source does not count, so deleting one filler leaves room for exactly one more.
    store.create_session("next", "/tmp", 1).unwrap();
    assert!(matches!(
        store.set_archived("next", true),
        Err(boblm_store::Error::ArchiveLimit(_))
    ));
    store.delete_session("filler-0").unwrap();
    store.set_archived("next", true).unwrap();
}
