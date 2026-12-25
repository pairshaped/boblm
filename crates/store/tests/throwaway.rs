use boblm_store::{HandoffDestination, NewSession, PeerSpawn, Store};

fn store() -> (tempfile::TempDir, Store) {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().join("throwaway.sqlite")).unwrap();
    (temp, store)
}
fn project(store: &Store) -> String {
    store.create_session("seed", "/tmp", 1).unwrap();
    store
        .reader()
        .unwrap()
        .sessions()
        .unwrap()
        .into_iter()
        .find(|session| session.id == "seed")
        .and_then(|session| session.project_id)
        .unwrap()
}
fn create(store: &Store, project: &str, id: &str, throwaway: bool) {
    store
        .create_session_with(
            NewSession {
                name: id,
                id,
                project_id: project,
                agent: "claude",
                model: "sonnet",
                effort: None,
                speed: None,
                created_at: 2,
            },
            None,
            throwaway,
        )
        .unwrap();
}
fn subagent(store: &Store, project: &str, root: &str, id: &str, throwaway: bool) {
    store
        .spawn_peer(PeerSpawn {
            request_id: id.into(),
            caller: root.into(),
            arguments: format!(r#"{{"id":"{id}"}}"#),
            project_id: project.into(),
            agent: "claude".into(),
            model: "sonnet".into(),
            effort: "high".into(),
            speed: None,
            title: id.into(),
            content: "work".into(),
            created_at: 3,
            parent_session_id: Some(root.into()),
            root_session_id: Some(root.into()),
            role: Some("implementer".into()),
            resolved: None,
            working_directory: None,
            account_key: None,
            throwaway,
            account_pinned: false,
        })
        .unwrap();
}

#[test]
fn the_flag_is_stored_with_the_chat_and_defaults_to_off() {
    let (_temp, store) = store();
    let project = project(&store);
    create(&store, &project, "plain", false);
    create(&store, &project, "temp", true);
    subagent(&store, &project, "plain", "kept-child", false);
    subagent(&store, &project, "plain", "temp-child", true);
    let reader = store.reader().unwrap();
    assert!(!reader.is_throwaway("plain").unwrap());
    assert!(reader.is_throwaway("temp").unwrap());
    assert!(!reader.is_throwaway("absent").unwrap());
    assert_eq!(reader.throwaway_subagents("plain").unwrap(), ["temp-child"]);
    assert!(reader.throwaway_subagents("temp").unwrap().is_empty());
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
fn a_throwaway_root_that_hands_off_keeps_the_handoff_lifecycle_and_its_replacement_inherits_the_flag()
 {
    let (_temp, store) = store();
    let project = project(&store);
    create(&store, &project, "source", true);
    subagent(&store, &project, "source", "child", true);
    store.transition("child", "queued", "started").unwrap();
    store
        .record_event(
            "child",
            "agent_event",
            serde_json::json!({"type":"result","subtype":"success"}),
            4,
        )
        .unwrap();
    assert!(
        store
            .request_cross_handoff(
                "source",
                &HandoffDestination {
                    source_reset: 50,
                    agent: "codex".into(),
                    model: boblm_tuning::MODEL_GPT_6_2_SOL.into(),
                    effort: Some("high".into()),
                    account_key: boblm_tuning::CODEX_ACCOUNT_KEY_PLAN.into(),
                },
                5,
            )
            .unwrap()
    );
    let replacement = store
        .finish_cross_handoff("source", "Summary", None, 6)
        .unwrap();
    acknowledge_bootstrap(&store, &replacement, 10);
    let reader = store.reader().unwrap();
    assert!(
        reader.is_throwaway(&replacement).unwrap(),
        "the flag is inherited"
    );
    assert!(reader.is_handoff_source("source").unwrap());
    // The source follows the ordinary lifecycle: archived, then due for deletion later.
    let rows = reader.sessions().unwrap();
    assert!(rows.iter().find(|row| row.id == "source").unwrap().archived);
    assert_eq!(reader.handoff_sources_due(10).unwrap().len(), 1);
    // The children now belong to the replacement.
    let child = rows.iter().find(|row| row.id == "child").unwrap();
    assert_eq!(
        child.parent_session_id.as_deref(),
        Some(replacement.as_str())
    );
    assert_eq!(reader.throwaway_subagents(&replacement).unwrap(), ["child"]);
    assert!(reader.throwaway_subagents("source").unwrap().is_empty());
    // Deleting the source, as the server does after a week, takes no children with it.
    store.delete_session("source").unwrap();
    assert!(!reader.session_deleted("child").unwrap());
    assert!(
        reader
            .sessions()
            .unwrap()
            .iter()
            .any(|row| row.id == "child")
    );
    // Deleting the replacement root deletes the repointed child with it.
    store.delete_session(&replacement).unwrap();
    assert!(reader.session_deleted("child").unwrap());
    assert!(reader.session_deleted(&replacement).unwrap());
}

#[test]
fn the_store_never_archives_a_throwaway_subagent() {
    let (_temp, store) = store();
    let project = project(&store);
    create(&store, &project, "root", false);
    subagent(&store, &project, "root", "temp-child", true);
    subagent(&store, &project, "root", "kept-child", false);
    // Archiving the root archives the kept subagent and leaves the throwaway one for the delete
    // path, even if it was spawned a moment before the archive.
    store.set_archived("root", true).unwrap();
    let rows = store.reader().unwrap().sessions().unwrap();
    let archived = |id: &str| rows.iter().find(|row| row.id == id).unwrap().archived;
    assert!(archived("root") && archived("kept-child"));
    assert!(!archived("temp-child"));
    // Archiving the throwaway subagent directly is refused with a sentence.
    let error = store.set_archived("temp-child", true).unwrap_err();
    assert!(
        error.to_string().contains("deleted instead of archived"),
        "{error}"
    );
    // Reopening is unaffected.
    store.set_archived("root", false).unwrap();
}

#[test]
fn a_throwaway_handoff_source_subagent_can_still_be_archived_and_is_not_deleted_with_the_root() {
    let (_temp, store) = store();
    let project = project(&store);
    create(&store, &project, "root", false);
    subagent(&store, &project, "root", "source", true);
    store.transition("source", "queued", "started").unwrap();
    store
        .record_event(
            "source",
            "agent_event",
            serde_json::json!({"type":"result","subtype":"success"}),
            4,
        )
        .unwrap();
    assert!(
        store
            .request_cross_handoff(
                "source",
                &HandoffDestination {
                    source_reset: 50,
                    agent: "codex".into(),
                    model: boblm_tuning::MODEL_GPT_6_2_SOL.into(),
                    effort: Some("high".into()),
                    account_key: boblm_tuning::CODEX_ACCOUNT_KEY_PLAN.into(),
                },
                5,
            )
            .unwrap()
    );
    store
        .finish_cross_handoff("source", "Summary", None, 6)
        .unwrap();
    let reader = store.reader().unwrap();
    assert!(reader.is_handoff_source("source").unwrap());
    // Archiving it, directly or through its root, keeps the handoff lifecycle.
    store.set_archived("source", true).unwrap();
    store.set_archived("root", true).unwrap();
    assert!(
        !reader
            .throwaway_subagents("root")
            .unwrap()
            .contains(&"source".to_owned()),
        "a handoff source is left for the handoff's own deletion"
    );
    assert!(
        !reader
            .orphaned_throwaways()
            .unwrap()
            .contains(&"source".to_owned())
    );
}
