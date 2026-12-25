use boblm_store::{HandoffDestination, NewSecretRequest, PeerSpawn, SecretClaim, Store};
use serde_json::json;

fn store() -> (tempfile::TempDir, Store) {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().join("reservation.sqlite")).unwrap();
    store.create_session("root", "/tmp", 1).unwrap();
    (temp, store)
}
fn subagent(store: &Store, id: &str, throwaway: bool) {
    let project = store
        .reader()
        .unwrap()
        .sessions()
        .unwrap()
        .into_iter()
        .find(|s| s.id == "root")
        .and_then(|s| s.project_id)
        .unwrap();
    store
        .spawn_peer(PeerSpawn {
            request_id: id.into(),
            caller: "root".into(),
            arguments: format!(r#"{{"id":"{id}"}}"#),
            project_id: project,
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
            throwaway,
            account_pinned: false,
        })
        .unwrap();
}
fn destination() -> HandoffDestination {
    HandoffDestination {
        source_reset: 50,
        agent: "codex".into(),
        model: boblm_tuning::MODEL_GPT_6_2_SOL.into(),
        effort: Some("high".into()),
        account_key: boblm_tuning::CODEX_ACCOUNT_KEY_PLAN.into(),
    }
}
const TTL: i64 = boblm_tuning::DELETION_RESERVATION_TTL.as_millis() as i64;
const SECRET: &str = "20000000-0000-4000-8000-000000000001";

#[test]
fn a_reserved_chat_and_its_subagents_start_no_handoff() {
    let (_temp, store) = store();
    subagent(&store, "child", false);
    store.reserve_deletion("root", 1_000).unwrap();
    assert!(
        !store
            .request_cross_handoff("root", &destination(), 1_001)
            .unwrap()
    );
    assert!(
        !store
            .request_cross_handoff("child", &destination(), 1_001)
            .unwrap()
    );
    // Letting go makes both start again.
    store.release_deletion("root").unwrap();
    assert!(
        store
            .request_cross_handoff("root", &destination(), 1_002)
            .unwrap()
    );
}

#[test]
fn a_reservation_that_was_never_released_expires() {
    let (_temp, store) = store();
    store.reserve_deletion("root", 1_000).unwrap();
    assert!(
        !store
            .request_cross_handoff("root", &destination(), 1_000 + TTL - 1)
            .unwrap()
    );
    assert!(
        store
            .request_cross_handoff("root", &destination(), 1_000 + TTL + 1)
            .unwrap(),
        "a deletion that died frees the chat"
    );
}

#[test]
fn renewing_a_reservation_keeps_a_long_cascade_protected() {
    let (_temp, store) = store();
    subagent(&store, "child", false);
    store.reserve_deletion("root", 1_000).unwrap();
    store.reserve_deletion("root", 1_000 + TTL - 1).unwrap();
    for id in ["root", "child"] {
        assert!(
            !store
                .request_cross_handoff(id, &destination(), 1_000 + TTL + 1)
                .unwrap(),
            "{id} is still reserved after the first reservation would have expired"
        );
    }
}

#[test]
fn a_credential_cannot_be_saved_while_the_chat_is_being_deleted() {
    let (_temp, store) = store();
    let keys = ["TOKEN".to_owned()];
    store
        .create_secret_request(
            NewSecretRequest {
                id: SECRET,
                session: "root",
                file: "/tmp/credential",
                key: &keys,
                expires_at: i64::MAX / 4,
                created_at: 1,
            },
            4,
        )
        .unwrap();
    store.reserve_deletion("root", 1_000).unwrap();
    assert_eq!(
        store.claim_secret_request(SECRET, 1_001).unwrap(),
        SecretClaim::Deleting
    );
    store.release_deletion("root").unwrap();
    assert!(matches!(
        store.claim_secret_request(SECRET, 1_002).unwrap(),
        SecretClaim::Claimed(_)
    ));
}

#[test]
fn reserving_refuses_a_chat_whose_set_cannot_be_deleted_and_reserves_nothing() {
    let (_temp, store) = store();
    subagent(&store, "one", false);
    subagent(&store, "two", false);
    assert!(
        store
            .request_cross_handoff("root", &destination(), 10)
            .unwrap()
    );
    let error = store.reserve_deletion("root", 20).unwrap_err();
    assert!(error.to_string().contains("handing off"), "{error}");
    // Nothing was reserved, so the subagents are not held either.
    let reader = store.reader().unwrap();
    assert!(reader.check_deletion("root").is_err());
    assert!(
        store.reserve_deletion("one", 20).is_ok(),
        "the subagent alone is deletable"
    );
}

#[test]
fn a_deleted_throwaway_is_found_by_unique_prefix_within_the_callers_project() {
    let (_temp, store) = store();
    store.create_session("elsewhere", "/other", 1).unwrap();
    subagent(&store, "abc-one", true);
    subagent(&store, "abc-two", false);
    store.delete_session("abc-one").unwrap();
    store.delete_session("abc-two").unwrap();
    let reader = store.reader().unwrap();
    assert_eq!(
        reader.deleted_throwaway_in_project("abc", "root").unwrap(),
        Some("abc-one".into()),
        "only the deleted throwaway counts, and it is unique"
    );
    assert_eq!(
        reader
            .deleted_throwaway_in_project("abc-two", "root")
            .unwrap(),
        None,
        "a kept chat's deletion is not a throwaway receipt"
    );
    assert_eq!(
        reader
            .deleted_throwaway_in_project("abc", "elsewhere")
            .unwrap(),
        None,
        "another project's caller cannot see it"
    );
}

#[test]
fn a_receipt_without_a_project_is_found_by_its_full_id_only_and_an_empty_prefix_matches_nothing() {
    let (_temp, store) = store();
    store.create_session("elsewhere", "/other", 1).unwrap();
    let id = "abcdef00-0000-4000-8000-000000000001";
    subagent(&store, id, true);
    store.delete_session(id).unwrap();
    // A receipt written before receipts recorded their project.
    rusqlite::Connection::open(store.path())
        .unwrap()
        .execute(
            "UPDATE deleted_sessions SET project_id = NULL WHERE id = ?1",
            [id],
        )
        .unwrap();
    let reader = store.reader().unwrap();
    assert_eq!(
        reader
            .deleted_throwaway_in_project(id, "elsewhere")
            .unwrap(),
        Some(id.into())
    );
    assert_eq!(
        reader
            .deleted_throwaway_in_project("abcdef", "root")
            .unwrap(),
        None,
        "without a project, only the full ID is enough"
    );
    assert_eq!(
        reader.deleted_throwaway_in_project("", "root").unwrap(),
        None
    );
    assert_eq!(
        reader.deleted_throwaway_in_project("  ", "root").unwrap(),
        None
    );
}

#[test]
fn a_report_failure_is_recorded_only_while_the_subagent_exists() {
    let (_temp, store) = store();
    subagent(&store, "child", false);
    store.transition("child", "queued", "started").unwrap();
    store
        .record_event(
            "child",
            "agent_event",
            json!({"type":"result","subtype":"success"}),
            50,
        )
        .unwrap();
    let seq = store.reader().unwrap().pending_subagent_reports().unwrap()[0].result_seq;
    assert!(
        store
            .fail_subagent_report("child", seq, 60, "no route", json!({"message":"no route"}))
            .unwrap()
    );
    let events = store
        .reader()
        .unwrap()
        .events_since("child", 0, 500)
        .unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|e| e.kind == "subagent_report_failed")
            .count(),
        1
    );
    store.delete_session("child").unwrap();
    assert!(
        !store
            .fail_subagent_report("child", seq, 70, "late", json!({"message":"late"}))
            .unwrap(),
        "nothing is written for a deleted subagent"
    );
}
