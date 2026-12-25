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
            account_pinned: false,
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

const LATE: i64 = 1_000_000;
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
    assert!(store.flag_for_review("root", 10, LATE).unwrap());
    assert!(
        !store.flag_for_review("root", 11, LATE).unwrap(),
        "already flagged"
    );
    assert!(row(&store, "root").review_flagged);

    message(&store, "root", 20);
    assert!(!row(&store, "root").review_flagged, "activity clears it");

    store.flag_for_review("root", 30, LATE).unwrap();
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
    store.flag_for_review("root", 10, LATE).unwrap();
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

fn last_activity(store: &Store, id: &str) -> i64 {
    store
        .reader()
        .unwrap()
        .stale_candidates()
        .unwrap()
        .into_iter()
        .find(|c| c.id == id)
        .unwrap()
        .last_activity
}
fn settle(store: &Store, id: &str) {
    store.transition(id, "queued", "started").unwrap();
}

#[test]
fn only_real_activity_counts_and_state_summary_noise_never_does() {
    let (_temp, store) = store();
    let baseline = last_activity(&store, "root");
    // What every usage refresh and status change appends to every chat, archived or not.
    store
        .record_event(
            "root",
            "state_summary",
            json!({"turnActive": false}),
            90_000,
        )
        .unwrap();
    store
        .publish_summary("root", json!({"turnActive": false}))
        .unwrap();
    for (kind, payload) in [
        ("delivery_changed", json!({})),
        ("session_stopping", json!({})),
        ("session_stopped", json!({})),
        ("session_renamed", json!({})),
        ("agent_event", json!({"type":"stream_event"})),
        ("agent_event", json!({"type":"usage"})),
        ("agent_event", json!({"type":"background_jobs"})),
        ("agent_event", json!({"type":"system","subtype":"init"})),
    ] {
        store.record_event("root", kind, payload, 90_000).unwrap();
    }
    assert_eq!(
        last_activity(&store, "root"),
        baseline,
        "noise is not activity"
    );

    let mut at = 100_000;
    for (kind, payload) in [
        ("message_appended", json!({})),
        ("questions_changed", json!({})),
        ("archive_changed", json!({"archived": true})),
        ("agent_event", json!({"type":"assistant"})),
        ("agent_event", json!({"type":"user"})),
        ("agent_event", json!({"type":"result"})),
        ("agent_event", json!({"type":"command_lifecycle"})),
    ] {
        store
            .record_event("root", kind, payload.clone(), at)
            .unwrap();
        assert_eq!(
            last_activity(&store, "root"),
            at,
            "{kind} {payload} is activity"
        );
        at += 1_000;
    }
}

#[test]
fn noise_does_not_clear_a_flag_but_activity_does() {
    let (_temp, store) = store();
    store.flag_for_review("root", 10, LATE).unwrap();
    store
        .record_event("root", "state_summary", json!({}), 20)
        .unwrap();
    store
        .record_event("root", "agent_event", json!({"type":"stream_event"}), 21)
        .unwrap();
    assert!(row(&store, "root").review_flagged);
    message(&store, "root", 22);
    assert!(!row(&store, "root").review_flagged);
}

#[test]
fn flagging_rechecks_everything_in_the_flagging_statement() {
    let (_temp, store) = store();
    message(&store, "root", 500);
    assert!(
        !store.flag_for_review("root", 600, 499).unwrap(),
        "activity after the cutoff blocks the flag"
    );
    store.set_kept("root", true, 600).unwrap();
    assert!(
        !store.flag_for_review("root", 601, LATE).unwrap(),
        "a Keep that landed after the snapshot is never overwritten"
    );
    assert!(row(&store, "root").kept && !row(&store, "root").review_flagged);
    store.set_kept("root", false, 602).unwrap();
    store
        .ask(
            "20000000-0000-4000-8000-000000000010",
            "root",
            "Which way?",
            &[],
            700,
        )
        .unwrap();
    assert!(
        !store.flag_for_review("root", 800, LATE).unwrap(),
        "open question"
    );
}

#[test]
fn an_unarchived_chat_with_queued_input_is_not_stale_but_an_archived_one_is() {
    let (_temp, store) = store();
    subagent(&store, "child"); // its first message is still queued
    let reader = store.reader().unwrap();
    assert!(!reader.is_stale("child", LATE).unwrap(), "queued input");
    settle(&store, "child");
    assert!(reader.is_stale("child", LATE).unwrap());
    assert!(!reader.is_stale("child", 0).unwrap(), "recent activity");
}

#[test]
fn a_stale_delete_refuses_when_activity_arrived_since_the_snapshot() {
    let (_temp, store) = store();
    subagent(&store, "reopened");
    subagent(&store, "pinged");
    subagent(&store, "quiet");
    for id in ["reopened", "pinged", "quiet"] {
        settle(&store, id);
    }
    store.set_archived("reopened", true).unwrap();
    // The sweep took its snapshot here...
    std::thread::sleep(std::time::Duration::from_millis(20));
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    std::thread::sleep(std::time::Duration::from_millis(20));
    // ...then the parent reopened one chat and pinged another.
    store.set_archived("reopened", false).unwrap();
    message(&store, "pinged", now_ms + 10_000);
    assert!(!store.delete_session_if_stale("reopened", now_ms).unwrap());
    assert!(!store.delete_session_if_stale("pinged", now_ms).unwrap());
    assert!(store.delete_session_if_stale("quiet", now_ms).unwrap());
    let reader = store.reader().unwrap();
    assert!(!reader.session_deleted("reopened").unwrap());
    assert!(!reader.session_deleted("pinged").unwrap());
    assert!(reader.session_deleted("quiet").unwrap());
    assert_eq!(reader.outstanding_messages("pinged").unwrap().len(), 0);
}

#[test]
fn deleting_a_chat_removes_its_pending_reports_and_records_whether_it_was_a_throwaway() {
    let (_temp, store) = store();
    subagent(&store, "child");
    settle(&store, "child");
    store
        .record_event(
            "child",
            "agent_event",
            json!({"type":"result","subtype":"success"}),
            50,
        )
        .unwrap();
    assert_eq!(
        store
            .reader()
            .unwrap()
            .pending_subagent_reports()
            .unwrap()
            .len(),
        1
    );
    store.delete_session("child").unwrap();
    let reader = store.reader().unwrap();
    assert!(reader.pending_subagent_reports().unwrap().is_empty());
    assert!(!reader.deleted_throwaway("child").unwrap());
}
