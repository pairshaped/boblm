use boblm_store::{HandoffDestination, PeerSpawn, Store};
use serde_json::json;

fn store() -> (tempfile::TempDir, Store) {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().join("stale.sqlite")).unwrap();
    store.create_session("root", "/tmp", 1).unwrap();
    (temp, store)
}
fn project(store: &Store) -> String {
    store
        .reader()
        .unwrap()
        .sessions()
        .unwrap()
        .into_iter()
        .find(|session| session.id == "root")
        .and_then(|session| session.project_id)
        .unwrap()
}
fn subagent(store: &Store, id: &str) {
    store
        .spawn_peer(PeerSpawn {
            request_id: id.into(),
            caller: "root".into(),
            arguments: format!(r#"{{"id":"{id}"}}"#),
            project_id: project(store),
            agent: "claude".into(),
            model: "sonnet".into(),
            effort: "high".into(),
            speed: None,
            title: id.into(),
            content: "work".into(),
            created_at: 3,
            parent_session_id: Some("root".into()),
            root_session_id: Some("root".into()),
            role: Some("implementer".into()),
            resolved: None,
            working_directory: None,
            account_key: None,
            throwaway: false,
        })
        .unwrap();
}
fn row(store: &Store, id: &str) -> boblm_store::Session {
    store
        .reader()
        .unwrap()
        .sessions()
        .unwrap()
        .into_iter()
        .find(|session| session.id == id)
        .unwrap()
}
fn review_events(store: &Store) -> Vec<serde_json::Value> {
    store
        .reader()
        .unwrap()
        .session_list_since(0, 256)
        .unwrap()
        .into_iter()
        .filter(|event| event.kind == "review_changed")
        .map(|event| serde_json::from_str(&event.payload).unwrap())
        .collect()
}
fn message(store: &Store, id: &str, at: i64) {
    store
        .record_event(
            id,
            "agent_event",
            json!({"type":"assistant","message":{"content":[{"type":"text","text":"x"}]}}),
            at,
        )
        .unwrap();
}

const DAY: i64 = 24 * 60 * 60 * 1000;

#[test]
fn the_check_is_claimed_once_per_interval_and_the_claim_survives_a_restart() {
    let (temp, store) = store();
    assert_eq!(
        store.reader().unwrap().stale_check_last_run().unwrap(),
        None
    );
    assert!(
        store.claim_stale_check(1_000, DAY).unwrap(),
        "never run: due"
    );
    assert!(!store.claim_stale_check(1_000 + DAY - 1, DAY).unwrap());
    assert_eq!(
        store.reader().unwrap().stale_check_last_run().unwrap(),
        Some(1_000)
    );
    drop(store);
    let reopened = Store::open(temp.path().join("stale.sqlite")).unwrap();
    assert!(
        !reopened.claim_stale_check(1_000 + DAY - 1, DAY).unwrap(),
        "a restart does not run the check again early"
    );
    assert!(reopened.claim_stale_check(1_000 + DAY, DAY).unwrap());
    assert!(!reopened.claim_stale_check(1_000 + DAY, DAY).unwrap());
}

#[test]
fn a_flag_is_cleared_by_new_activity_and_by_reopening_and_each_change_is_announced() {
    let (_temp, store) = store();
    assert!(store.flag_for_review("root", 10).unwrap());
    assert!(
        !store.flag_for_review("root", 11).unwrap(),
        "already flagged"
    );
    assert!(row(&store, "root").review_flagged);

    message(&store, "root", 20);
    assert!(!row(&store, "root").review_flagged, "activity clears it");

    store.flag_for_review("root", 30).unwrap();
    store.set_archived("root", true).unwrap();
    assert!(
        row(&store, "root").review_flagged,
        "archiving is not activity"
    );
    store.set_archived("root", false).unwrap();
    assert!(!row(&store, "root").review_flagged, "reopening clears it");

    let events = review_events(&store);
    assert_eq!(
        events,
        vec![
            json!({"reviewFlagged":true,"kept":false}),
            json!({"reviewFlagged":false,"kept":false}),
            json!({"reviewFlagged":true,"kept":false}),
            json!({"reviewFlagged":false,"kept":false}),
        ]
    );
}

#[test]
fn keep_is_permanent_until_unkept_and_only_applies_to_top_level_chats() {
    let (_temp, store) = store();
    subagent(&store, "child");
    store.flag_for_review("root", 10).unwrap();
    assert!(store.set_kept("root", true, 11).unwrap());
    let kept = row(&store, "root");
    assert!(kept.kept && !kept.review_flagged, "keeping clears the flag");
    assert!(!store.set_kept("root", true, 12).unwrap(), "already kept");

    message(&store, "root", 20);
    store.set_archived("root", true).unwrap();
    store.set_archived("root", false).unwrap();
    assert!(
        row(&store, "root").kept,
        "activity and reopening never unkeep"
    );

    assert!(store.set_kept("root", false, 30).unwrap());
    assert!(!row(&store, "root").kept);

    assert!(!store.set_kept("child", true, 31).unwrap());
    assert!(!row(&store, "child").kept, "a subagent cannot be kept");
    assert_eq!(
        review_events(&store).last().unwrap(),
        &json!({"reviewFlagged":false,"kept":false})
    );
}

#[test]
fn candidates_report_last_activity_and_leave_out_handoff_sources() {
    let (_temp, store) = store();
    subagent(&store, "child");
    message(&store, "root", 500);
    message(&store, "child", 700);
    let candidates = store.reader().unwrap().stale_candidates().unwrap();
    let root = candidates.iter().find(|c| c.id == "root").unwrap();
    let child = candidates.iter().find(|c| c.id == "child").unwrap();
    assert_eq!((root.subagent, root.last_activity), (0, 500));
    assert_eq!((child.subagent, child.last_activity), (1, 700));

    assert!(
        store
            .request_cross_handoff(
                "root",
                &HandoffDestination {
                    source_reset: 50,
                    agent: "codex".into(),
                    model: boblm_tuning::MODEL_GPT_6_2_SOL.into(),
                    effort: Some("high".into()),
                    account_key: boblm_tuning::CODEX_ACCOUNT_KEY_PLAN.into(),
                },
                800,
            )
            .unwrap()
    );
    let replacement = store
        .finish_cross_handoff("root", "Summary", None, 900)
        .unwrap();
    let candidates = store.reader().unwrap().stale_candidates().unwrap();
    assert!(
        candidates.iter().all(|c| c.id != "root"),
        "a handoff source is deleted by its own lifecycle, never flagged"
    );
    assert!(candidates.iter().any(|c| c.id == replacement));
}
