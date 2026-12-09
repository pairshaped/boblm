//! The manual move's transaction checks that the chat is still archived, still on the
//! source account and without accepted input, so a message accepted mid-move wins.
use boblm_store::{ClaudeHandoff, NewMessage, Store};

const A: &str = "claude-plan-a";
const B: &str = "claude-plan-b";

fn change() -> ClaudeHandoff {
    ClaudeHandoff {
        source: B.into(),
        target: A.into(),
        account_id: Some("account-a".into()),
        source_reset: 4_000_000_000,
    }
}
fn store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("move.sqlite")).unwrap();
    store.create_session("s", "/fake", 1).unwrap();
    store.set_claude_account_key("s", B).unwrap();
    (dir, store)
}
fn key(store: &Store) -> Option<String> {
    store.reader().unwrap().sessions().unwrap()[0]
        .account_key
        .clone()
}

#[test]
fn the_move_switches_account_identity_and_exclusion_together_only_when_archived_and_quiet() {
    let (_dir, store) = store();
    // An open chat is never moved: an owner message may have reopened it.
    assert!(!store.move_claude_account("s", &change(), 10).unwrap());
    assert_eq!(key(&store).as_deref(), Some(B));
    store.set_archived("s", true).unwrap();
    // Accepted input that has not been consumed blocks the move.
    store
        .append(NewMessage {
            uuid: "00000000-0000-4000-8000-000000000001",
            session: "s",
            role: "user",
            content: "hello",
            delivery_state: "queued",
            created_at: 5,
        })
        .unwrap();
    assert!(!store.move_claude_account("s", &change(), 10).unwrap());
    assert_eq!(key(&store).as_deref(), Some(B));
    assert!(
        store
            .reader()
            .unwrap()
            .claude_account_handoffs("s")
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_quiet_archived_chat_on_the_source_account_moves_once() {
    let (_dir, store) = store();
    store.set_archived("s", true).unwrap();
    assert!(store.move_claude_account("s", &change(), 10).unwrap());
    let session = &store.reader().unwrap().sessions().unwrap()[0];
    assert_eq!(session.account_key.as_deref(), Some(A));
    assert_eq!(session.account_id.as_deref(), Some("account-a"));
    assert_eq!(
        store
            .reader()
            .unwrap()
            .claude_account_handoffs("s")
            .unwrap(),
        vec![(B.to_owned(), 4_000_000_000)]
    );
    // No cutoff note: the owner asked for this move, nothing was cut off.
    assert!(
        store
            .reader()
            .unwrap()
            .outstanding_messages("s")
            .unwrap()
            .is_empty()
    );
    // A stale second request names a source the chat no longer uses.
    assert!(!store.move_claude_account("s", &change(), 11).unwrap());
    assert_eq!(key(&store).as_deref(), Some(A));
}

fn error_event(store: &Store, text: &str, at: i64) {
    store
        .record_event(
            "s",
            "agent_event",
            serde_json::json!({"type":"assistant","message":{"content":[{"type":"text","text":format!("Claude reported an error: {text}")}]}}),
            at,
        )
        .unwrap();
    store
        .record_event(
            "s",
            "agent_event",
            serde_json::json!({"type":"result","subtype":"error_during_execution","is_error":true}),
            at,
        )
        .unwrap();
}
fn told_to_continue(store: &Store, now: i64) -> bool {
    store.handoff_claude_account("s", &change(), now).unwrap();
    store
        .reader()
        .unwrap()
        .outstanding_messages("s")
        .unwrap()
        .iter()
        .any(|message| message.content.contains("last turn was cut off"))
}

#[test]
fn an_unnamed_limit_failure_tells_a_chat_that_moves_soon_after_to_continue_and_a_stale_one_does_not()
 {
    let hour_ms = i64::try_from(boblm_tuning::CLAUDE_LIMIT_NOTE_WINDOW.as_millis()).unwrap();
    let failed_at = 1_000_000;
    let unnamed = "You've hit your limit. Resets Nov 10.";
    // Soon after the failure, with no successful turn since, the chat is told to continue.
    let (_dir, fresh) = store();
    error_event(&fresh, unnamed, failed_at);
    assert!(told_to_continue(&fresh, failed_at + hour_ms / 2));
    // After the window the cut-off is stale and starts no turn.
    let (_dir, stale) = store();
    error_event(&stale, unnamed, failed_at);
    assert!(!told_to_continue(&stale, failed_at + hour_ms + 1));
    // A successful turn since the failure means nothing was left cut off.
    let (_dir, recovered) = store();
    error_event(&recovered, unnamed, failed_at);
    recovered
        .record_event(
            "s",
            "agent_event",
            serde_json::json!({"type":"result","subtype":"success","is_error":false}),
            failed_at + 10,
        )
        .unwrap();
    assert!(!told_to_continue(&recovered, failed_at + 20));
    // A five-hour limit is never a reason to continue elsewhere, and neither is any other error.
    for text in ["5-hour usage limit reached.", "server overloaded"] {
        let (_dir, other) = store();
        error_event(&other, text, failed_at);
        assert!(!told_to_continue(&other, failed_at + 20), "{text}");
    }
    // A named weekly limit still counts even though the generic phrases do not match it.
    let (_dir, weekly) = store();
    error_event(&weekly, "You've hit your 7-day quota.", failed_at);
    assert!(told_to_continue(&weekly, failed_at + 20));
}

fn agent(store: &Store, payload: serde_json::Value, at: i64) {
    store.record_event("s", "agent_event", payload, at).unwrap();
}
fn job_note(store: &Store) -> bool {
    store.set_archived("s", true).unwrap();
    assert!(store.move_claude_account("s", &change(), 100).unwrap());
    store
        .reader()
        .unwrap()
        .outstanding_messages("s")
        .unwrap()
        .iter()
        .any(|message| message.content.contains("waiting on background commands"))
}

#[test]
fn a_move_after_a_turn_that_ended_with_jobs_queues_a_note_unless_the_wake_ran() {
    let snapshot = |count: usize| {
        let tasks: Vec<_> = (0..count)
            .map(
                |n| serde_json::json!({"id":format!("j{n}"),"command":"bin/check","agentKey":null}),
            )
            .collect();
        serde_json::json!({"type":"background_jobs","snapshot":{"available":true,"tasks":tasks}})
    };
    let result = || serde_json::json!({"type":"result","subtype":"success","is_error":false});
    // The turn ended with a job, which then finished with no turn started: the wake was lost.
    let (_dir, lost) = store();
    agent(&lost, snapshot(1), 1);
    agent(&lost, result(), 2);
    agent(&lost, snapshot(0), 3);
    assert!(job_note(&lost));
    // No jobs at the end of the turn, so nothing was waiting.
    let (_dir, none) = store();
    agent(&none, snapshot(0), 1);
    agent(&none, result(), 2);
    assert!(!job_note(&none));
    // The notice woke the chat and that turn ended too.
    let (_dir, woken) = store();
    agent(&woken, snapshot(1), 1);
    agent(&woken, result(), 2);
    agent(&woken, snapshot(0), 3);
    agent(
        &woken,
        serde_json::json!({"type":"assistant","message":{"content":[]}}),
        4,
    );
    agent(&woken, snapshot(0), 5);
    agent(&woken, result(), 6);
    assert!(!job_note(&woken));
    // Callers move only a chat whose newest activity is a result, so the transaction itself
    // reads the inventory the latest result ended with. A turn the wake started and left
    // running is refused earlier, by the quiet test, and never reaches here.
    let (_dir, running) = store();
    agent(&running, snapshot(1), 1);
    agent(&running, result(), 2);
    agent(
        &running,
        serde_json::json!({"type":"assistant","message":{"content":[]}}),
        3,
    );
    assert!(job_note(&running));
}

fn snapshot(count: usize) -> serde_json::Value {
    let tasks: Vec<_> = (0..count)
        .map(|n| serde_json::json!({"id":format!("j{n}"),"command":"bin/check","agentKey":null}))
        .collect();
    serde_json::json!({"type":"background_jobs","snapshot":{"available":true,"tasks":tasks}})
}
fn notes(store: &Store) -> Vec<String> {
    store
        .reader()
        .unwrap()
        .outstanding_messages("s")
        .unwrap()
        .into_iter()
        .map(|message| message.content)
        .collect()
}

#[test]
fn a_stale_job_snapshot_from_before_an_earlier_move_never_queues_a_second_note() {
    let result = || serde_json::json!({"type":"result","subtype":"success","is_error":false});
    let (_dir, store) = store();
    agent(&store, snapshot(1), 1);
    agent(&store, result(), 2);
    store.set_archived("s", true).unwrap();
    assert!(store.move_claude_account("s", &change(), 100).unwrap());
    assert_eq!(notes(&store).len(), 1);
    // The note is consumed, and the chat later moves back after a quiet turn that left no job
    // snapshot of its own.
    let note = store.reader().unwrap().outstanding_messages("s").unwrap()[0]
        .uuid
        .clone();
    store.transition(&note, "queued", "dispatching").unwrap();
    store.transition(&note, "dispatching", "started").unwrap();
    agent(&store, result(), 200);
    store.set_archived("s", false).unwrap();
    store.set_archived("s", true).unwrap();
    let back = ClaudeHandoff {
        source: A.into(),
        target: B.into(),
        account_id: Some("account-b".into()),
        source_reset: 4_000_000_000,
    };
    assert!(store.move_claude_account("s", &back, 300).unwrap());
    assert!(
        notes(&store).is_empty(),
        "the old snapshot is not read again"
    );
}

#[test]
fn a_chat_cut_off_and_waiting_on_jobs_gets_one_combined_note() {
    let hour_ms = i64::try_from(boblm_tuning::CLAUDE_LIMIT_NOTE_WINDOW.as_millis()).unwrap();
    let (_dir, store) = store();
    agent(&store, snapshot(1), 1);
    error_event(&store, "Weekly limit reached. Resets Nov 10.", 1_000_000);
    store.set_archived("s", true).unwrap();
    store
        .exhaust_claude_account("s", B, 4_000_000_000, true)
        .unwrap();
    assert!(
        store
            .move_claude_account("s", &change(), 1_000_000 + hour_ms / 2)
            .unwrap()
    );
    let notes = notes(&store);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].contains("cut off"));
    assert!(notes[0].contains("background commands"));
}

#[test]
fn a_marked_weekly_cut_off_keeps_its_note_however_long_the_chat_waited() {
    let hour_ms = i64::try_from(boblm_tuning::CLAUDE_LIMIT_NOTE_WINDOW.as_millis()).unwrap();
    // Marked: the account was exhausted, so the continuation row has no expiry.
    let (_dir, marked) = store();
    error_event(&marked, "Weekly limit reached. Resets Nov 10.", 1_000_000);
    marked
        .exhaust_claude_account("s", B, 4_000_000_000, true)
        .unwrap();
    assert!(told_to_continue(&marked, 1_000_000 + 3 * 24 * hour_ms));
    // The row went with the note that answered it.
    assert!(
        !marked
            .reader()
            .unwrap()
            .claude_account_needs_continuation("s")
            .unwrap()
    );
    // Unmarked: the same text with no mark expires after the window, and a five-hour limit
    // never gets a note at all.
    let (_dir, unmarked) = store();
    error_event(&unmarked, "Weekly limit reached. Resets Nov 10.", 1_000_000);
    assert!(!told_to_continue(&unmarked, 1_000_000 + hour_ms + 1));
    // A successful turn clears the row, so nothing is left to continue.
    let (_dir, recovered) = store();
    error_event(&recovered, "Weekly limit reached.", 1_000_000);
    recovered
        .exhaust_claude_account("s", B, 4_000_000_000, true)
        .unwrap();
    recovered.clear_claude_account_continuation("s").unwrap();
    assert!(!told_to_continue(&recovered, 1_000_000 + 3 * 24 * hour_ms));
}

#[test]
fn a_context_overflow_result_is_not_a_success_for_the_cut_off_note() {
    let (_dir, store) = store();
    error_event(&store, "You've hit your limit. Resets Nov 10.", 1_000_000);
    agent(
        &store,
        serde_json::json!({"type":"result","subtype":"context_overflow","is_error":false}),
        1_000_010,
    );
    assert!(told_to_continue(&store, 1_000_020));
}
