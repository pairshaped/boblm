use async_trait::async_trait;
use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use boblm_protocol::{Event, Priority};
use boblm_runner::{Driver, DriverFactory};
use boblm_server::app::App;
use boblm_store::{Session, Store};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use std::{io, sync::Arc, time::Duration};
use tokio::sync::Notify;
use tower::ServiceExt;

const TOKEN: &str = "agent-deletion-test-owner-token";
const CHILD: &str = "10000000-0000-4000-8000-000000000001";
struct NeverSpawn;
#[async_trait]
impl DriverFactory for NeverSpawn {
    async fn spawn(&self, _: &Session) -> io::Result<Box<dyn Driver>> {
        panic!("chat deletion must not start a provider")
    }
}
fn fixture() -> (tempfile::TempDir, Store) {
    let temp = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target")).unwrap();
    let store = Store::open(temp.path().join("deletion.sqlite")).unwrap();
    for id in ["caller", "target", "root"] {
        store.create_session(id, "/project", 1).unwrap();
    }
    store
        .create_session("foreign", "/other-project", 1)
        .unwrap();
    (temp, store)
}
fn child(store: &Store) {
    child_named(store, CHILD);
}
fn child_named(store: &Store, id: &str) {
    let project = store
        .reader()
        .unwrap()
        .sessions()
        .unwrap()
        .into_iter()
        .find(|session| session.id == "root")
        .unwrap()
        .project_id
        .unwrap();
    store
        .spawn_peer(boblm_store::PeerSpawn {
            request_id: id.into(),
            caller: "root".into(),
            arguments: format!(r#"{{"id":"{id}"}}"#),
            project_id: project,
            agent: "claude".into(),
            model: "sonnet".into(),
            effort: "high".into(),
            speed: None,
            title: "Deletion fixture".into(),
            content: "work".into(),
            created_at: 2,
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
async fn call(router: &axum::Router, caller: &str, prefix: &str, request: &str) -> Value {
    let capability = boblm_server::mcp::session_token(TOKEN, caller);
    let response = router.clone().oneshot(Request::builder().method("POST").uri(format!("/mcp/{caller}"))
        .header("Host", "127.0.0.1").header("Authorization", format!("Bearer {capability}"))
        .header("Content-Type", "application/json").header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", "2025-11-25")
        .body(Body::from(json!({"jsonrpc":"2.0", "id":1, "method":"tools/call", "params":{
            "name":"delete_chat", "arguments":{"sessionIdPrefix":prefix,"requestId":request}
        }}).to_string())).unwrap()).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap()
}
fn text(reply: &Value) -> &str {
    reply["result"]["content"][0]["text"].as_str().unwrap()
}

#[derive(Clone, Default)]
struct SlowShutdown {
    input: Arc<Notify>,
    stopping: Arc<Notify>,
    finish: Arc<Notify>,
}

#[async_trait]
impl DriverFactory for SlowShutdown {
    async fn spawn(&self, session: &Session) -> io::Result<Box<dyn Driver>> {
        assert_eq!(session.id, CHILD);
        Ok(Box::new(self.clone()))
    }
}

#[async_trait]
impl Driver for SlowShutdown {
    async fn send(&mut self, _: &str, _: &str, _: Option<Priority>) -> io::Result<()> {
        self.input.notify_one();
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
        self.stopping.notify_one();
        self.finish.notified().await;
        Ok(())
    }
}

async fn command(router: &axum::Router, name: &str, body: Value) -> (StatusCode, Value) {
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/commands/{name}"))
                .header("Authorization", format!("Bearer {TOKEN}"))
                .header("Content-Type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&body).unwrap())
}

const DELETION_TEST_DEADLINE: Duration = Duration::from_secs(2);

async fn running_child(store: &Store) -> (Arc<App>, axum::Router, SlowShutdown) {
    child(store);
    let shutdown = SlowShutdown::default();
    let app = App::open(store.clone(), Arc::new(shutdown.clone()), TOKEN.into())
        .await
        .unwrap();
    let router = app.router(None);
    let (status, reply) = command(
        &router,
        "sendMessage",
        json!({"sessionId":CHILD, "messageId":uuid::Uuid::new_v4().to_string(), "content":"Start the child"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    tokio::time::timeout(DELETION_TEST_DEADLINE, shutdown.input.notified())
        .await
        .expect("the fake child should receive input");
    // Mark the rows archived while the fake provider is attached so its shutdown
    // pauses the actual Delete command.
    for id in ["root", CHILD] {
        store.set_archived(id, true).unwrap();
    }
    (app, router, shutdown)
}

#[tokio::test]
async fn slow_chat_deletion_keeps_other_chats_responsive_and_blocks_its_cascade() {
    let (_temp, store) = fixture();
    let (app, router, shutdown) = running_child(&store).await;
    let deadline = DELETION_TEST_DEADLINE;
    let delete_router = router.clone();
    let deletion = tokio::spawn(async move {
        command(&delete_router, "deleteSession", json!({"sessionId":"root"})).await
    });
    tokio::time::timeout(deadline, shutdown.stopping.notified())
        .await
        .expect("the cascade should reach the fake child");

    let (status, list) =
        tokio::time::timeout(deadline, command(&router, "listSessions", json!({})))
            .await
            .expect("the chat list should respond while the cascade is paused");
    assert_eq!(status, StatusCode::OK, "{list}");
    let mut ids: Vec<_> = list["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|session| session["sessionId"].as_str().unwrap())
        .collect();
    ids.sort_unstable();
    assert_eq!(ids, ["caller", "foreign", "target"]);

    for (name, id) in [
        ("reopenSession", "root"),
        ("archiveSession", CHILD),
        ("deleteSession", "root"),
        ("deleteSession", CHILD),
    ] {
        let (status, reply) =
            tokio::time::timeout(deadline, command(&router, name, json!({"sessionId":id})))
                .await
                .expect("commands for a chat being deleted should return promptly");
        assert_eq!(status, StatusCode::CONFLICT, "{reply}");
        assert!(
            reply["message"].as_str().unwrap().contains("being deleted"),
            "{reply}"
        );
    }
    let project = store
        .reader()
        .unwrap()
        .sessions()
        .unwrap()
        .into_iter()
        .find(|session| session.id == CHILD)
        .unwrap()
        .project_id
        .unwrap();
    let (status, reply) = tokio::time::timeout(
        deadline,
        command(
            &router,
            "createSession",
            json!({"sessionId":CHILD, "projectId":project, "model":"sonnet"}),
        ),
    )
    .await
    .expect("a create retry for the child should return promptly");
    assert_eq!(status, StatusCode::CONFLICT, "{reply}");
    assert_eq!(reply["code"], "chat_deleting");
    // The checks the deletion made stay true while it runs: no handoff can start on any chat in
    // the set, so the cascade cannot be refused halfway.
    for id in ["root", CHILD] {
        assert!(
            !store
                .request_cross_handoff(
                    id,
                    &boblm_store::HandoffDestination {
                        source_reset: 50,
                        agent: "codex".into(),
                        model: boblm_tuning::MODEL_GPT_6_2_SOL.into(),
                        effort: Some("high".into()),
                        account_key: boblm_tuning::CODEX_ACCOUNT_KEY_PLAN.into(),
                    },
                    boblm_server::schedule::now_ms(),
                )
                .unwrap(),
            "{id} starts no handoff while it is being deleted"
        );
    }
    assert!(!deletion.is_finished());
    shutdown.finish.notify_one();
    let (status, reply) = tokio::time::timeout(deadline, deletion)
        .await
        .expect("the cascade should finish after the child exits")
        .unwrap();
    assert_eq!(status, StatusCode::OK, "{reply}");
    app.shutdown().await.unwrap();
}

#[tokio::test]
async fn refused_agent_deletion_restores_the_root_and_releases_the_prepared_child() {
    let (_temp, store) = fixture();
    let (app, router, shutdown) = running_child(&store).await;
    let delete_router = router.clone();
    let deletion = tokio::spawn(async move {
        call(
            &delete_router,
            "caller",
            "root",
            &uuid::Uuid::new_v4().to_string(),
        )
        .await
    });
    tokio::time::timeout(DELETION_TEST_DEADLINE, shutdown.stopping.notified())
        .await
        .expect("the child should stop during preparation");

    store
        .ask("late-question", "root", "Keep this?", &[], 3)
        .unwrap();
    shutdown.finish.notify_one();
    let reply = tokio::time::timeout(DELETION_TEST_DEADLINE, deletion)
        .await
        .expect("the root should recheck the deletion guards")
        .unwrap();
    assert_eq!(reply["result"]["isError"], true, "{reply}");
    assert!(
        text(&reply).contains("unanswered owner question"),
        "{reply}"
    );

    // The refusal cancelled the prepared child: it takes input again and its agent restarts. A
    // runner left prepared would refuse the message as "being deleted".
    let (status, reply) = command(
        &router,
        "sendMessage",
        json!({"sessionId":CHILD, "messageId":uuid::Uuid::new_v4().to_string(), "content":"Carry on"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    tokio::time::timeout(DELETION_TEST_DEADLINE, shutdown.input.notified())
        .await
        .expect("the restored child should receive the new input");

    // Rename is refused by a prepared runner, even after its provider has stopped.
    for id in ["root", CHILD] {
        let (status, reply) = command(
            &router,
            "renameSession",
            json!({"sessionId":id, "name":"Still here"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{reply}");
    }
    // The restarted child's provider also pauses on shutdown.
    shutdown.finish.notify_one();
    app.shutdown().await.unwrap();
}

#[tokio::test]
async fn agent_deletion_refuses_missing_self_and_questioned_chats() {
    let (temp, store) = fixture();
    child(&store);
    let app = App::open(store.clone(), Arc::new(NeverSpawn), TOKEN.into())
        .await
        .unwrap();
    let router = app.router(Some(temp.path().into()));
    for (prefix, expected) in [
        ("does-not-exist", "No chat's ID starts with this prefix."),
        ("caller", "You cannot delete your own chat"),
    ] {
        let reply = call(&router, "caller", prefix, &uuid::Uuid::new_v4().to_string()).await;
        assert_eq!(reply["result"]["isError"], true, "{reply}");
        assert!(text(&reply).contains(expected), "{reply}");
    }
    store
        .ask("question", "target", "Keep this?", &[], 3)
        .unwrap();
    let refused = call(
        &router,
        "caller",
        "target",
        &uuid::Uuid::new_v4().to_string(),
    )
    .await;
    assert_eq!(refused["result"]["isError"], true);
    assert!(text(&refused).contains("unanswered owner question"));
    assert!(!store.reader().unwrap().session_deleted("target").unwrap());
    assert!(!store.reader().unwrap().session_deleted(CHILD).unwrap());
    app.shutdown().await.unwrap();
}

#[tokio::test]
async fn agent_deletion_reaches_chats_in_other_projects_by_id_or_unique_prefix() {
    let (temp, store) = fixture();
    store
        .create_session("foreign-one", "/other-project", 1)
        .unwrap();
    store
        .create_session("foreign-two", "/third-project", 1)
        .unwrap();
    let app = App::open(store.clone(), Arc::new(NeverSpawn), TOKEN.into())
        .await
        .unwrap();
    let router = app.router(Some(temp.path().into()));
    let ambiguous = call(
        &router,
        "caller",
        "foreign-",
        &uuid::Uuid::new_v4().to_string(),
    )
    .await;
    assert_eq!(ambiguous["result"]["isError"], true, "{ambiguous}");
    assert!(
        text(&ambiguous).contains("More than one chat's ID starts with"),
        "{ambiguous}"
    );
    // `foreign` is a prefix of both but is also a full ID, so it names exactly that chat.
    let exact = call(
        &router,
        "caller",
        "foreign",
        &uuid::Uuid::new_v4().to_string(),
    )
    .await;
    assert_eq!(exact["result"]["isError"], json!(false), "{exact}");
    assert!(store.reader().unwrap().session_deleted("foreign").unwrap());
    let request = uuid::Uuid::new_v4().to_string();
    let prefixed = call(&router, "caller", "foreign-o", &request).await;
    assert_eq!(prefixed["result"]["isError"], json!(false), "{prefixed}");
    assert!(
        store
            .reader()
            .unwrap()
            .session_deleted("foreign-one")
            .unwrap()
    );
    // The retry resolves through the receipt even though the prefix now matches nothing.
    let retry = call(&router, "caller", "foreign-o", &request).await;
    assert_eq!(retry["result"]["isError"], json!(false), "{retry}");
    assert!(
        !store
            .reader()
            .unwrap()
            .session_deleted("foreign-two")
            .unwrap()
    );
}

#[tokio::test]
async fn agent_deletion_receipt_survives_retry_restart_and_conflicting_reuse() {
    let (temp, store) = fixture();
    store.set_archived("target", true).unwrap();
    let app = App::open(store.clone(), Arc::new(NeverSpawn), TOKEN.into())
        .await
        .unwrap();
    let router = app.router(Some(temp.path().into()));
    let request = uuid::Uuid::new_v4().to_string();
    let (first, concurrent_retry) = tokio::join!(
        call(&router, "caller", "tar", &request),
        call(&router, "caller", "tar", &request),
    );
    assert_eq!(first, concurrent_retry);
    assert_eq!(first["result"]["isError"], false, "{first}");
    let receipt: Value = serde_json::from_str(text(&first)).unwrap();
    assert_eq!(
        receipt,
        json!({"requestId":request,"sessionId":"target","deleted":true,"deletedBySessionId":"caller"})
    );
    assert_eq!(call(&router, "caller", "tar", &request).await, first);
    assert!(store.reader().unwrap().session_deleted("target").unwrap());
    assert_eq!(
        store
            .reader()
            .unwrap()
            .deletion_actor("target")
            .unwrap()
            .as_deref(),
        Some("caller")
    );
    assert_eq!(
        store
            .reader()
            .unwrap()
            .agent_deletion_receipt(&request)
            .unwrap()
            .unwrap()
            .caller,
        "caller"
    );
    // Prefix identity remains the original request even if another chat later matches it.
    store.create_session("target-later", "/project", 5).unwrap();
    assert_eq!(call(&router, "caller", "tar", &request).await, first);
    for (caller, prefix) in [("caller", "root"), ("root", "tar")] {
        let conflict = call(&router, caller, prefix, &request).await;
        assert_eq!(conflict["result"]["isError"], true);
        assert!(text(&conflict).contains("fresh UUID"));
    }
    app.shutdown().await.unwrap();
    let store = Store::open(temp.path().join("deletion.sqlite")).unwrap();
    let app = App::open(store, Arc::new(NeverSpawn), TOKEN.into())
        .await
        .unwrap();
    assert_eq!(
        call(
            &app.router(Some(temp.path().into())),
            "caller",
            "tar",
            &request
        )
        .await,
        first
    );
    app.shutdown().await.unwrap();
}

#[tokio::test]
async fn agent_deletion_cascades_archived_children_and_protects_their_questions() {
    let (temp, store) = fixture();
    child(&store);
    for id in ["root", CHILD] {
        store.set_archived(id, true).unwrap();
    }
    store
        .ask("question", CHILD, "Keep my work?", &[], 3)
        .unwrap();
    let app = App::open(store.clone(), Arc::new(NeverSpawn), TOKEN.into())
        .await
        .unwrap();
    let router = app.router(Some(temp.path().into()));
    let self_cascade = call(&router, CHILD, "root", &uuid::Uuid::new_v4().to_string()).await;
    assert_eq!(self_cascade["result"]["isError"], true);
    assert!(text(&self_cascade).contains("your own chat"));
    let request = uuid::Uuid::new_v4().to_string();
    let refused = call(&router, "caller", "root", &request).await;
    assert_eq!(refused["result"]["isError"], true);
    assert!(text(&refused).contains("unanswered owner question"));
    assert!(!store.reader().unwrap().session_deleted("root").unwrap());
    assert!(!store.reader().unwrap().session_deleted(CHILD).unwrap());
    // Deferring uses the idle nudge's definition of an answered or set-aside question.
    store.discuss_question_later("question", CHILD, 4).unwrap();
    let deleted = call(&router, "caller", "root", &request).await;
    assert_eq!(deleted["result"]["isError"], false, "{deleted}");
    for id in ["root", CHILD] {
        assert!(store.reader().unwrap().session_deleted(id).unwrap());
        assert_eq!(
            store
                .reader()
                .unwrap()
                .deletion_actor(id)
                .unwrap()
                .as_deref(),
            Some("caller")
        );
    }
    assert_eq!(call(&router, "caller", "root", &request).await, deleted);
    app.shutdown().await.unwrap();
}

#[tokio::test]
async fn agent_deletion_ignores_retired_and_answered_questions() {
    let (temp, store) = fixture();
    store.set_archived("target", true).unwrap();
    store.ask("retired", "target", "Old?", &[], 3).unwrap();
    store.delete_question("retired", "target", 4).unwrap();
    store
        .ask("answered", "target", "Finished?", &[], 3)
        .unwrap();
    store
        .answer_question("answered", "target", "Yes", 4)
        .unwrap();
    let app = App::open(store, Arc::new(NeverSpawn), TOKEN.into())
        .await
        .unwrap();
    let reply = call(
        &app.router(Some(temp.path().into())),
        "caller",
        "target",
        &uuid::Uuid::new_v4().to_string(),
    )
    .await;
    assert_eq!(reply["result"]["isError"], false, "{reply}");
    app.shutdown().await.unwrap();
}

#[tokio::test]
async fn owner_deletion_keeps_its_existing_permissions_and_no_agent_attribution() {
    let (temp, store) = fixture();
    child(&store);
    for id in ["root", CHILD] {
        store.set_archived(id, true).unwrap();
    }
    store
        .ask("question", CHILD, "Keep my work?", &[], 3)
        .unwrap();
    let app = App::open(store.clone(), Arc::new(NeverSpawn), TOKEN.into())
        .await
        .unwrap();
    let router = app.router(Some(temp.path().into()));
    for _ in 0..2 {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/commands/deleteSession")
                    .header("Authorization", format!("Bearer {TOKEN}"))
                    .header("Content-Type", "application/json")
                    .body(Body::from(json!({"sessionId":"root"}).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }
    for id in ["root", CHILD] {
        assert!(store.reader().unwrap().session_deleted(id).unwrap());
        assert_eq!(store.reader().unwrap().deletion_actor(id).unwrap(), None);
    }
    app.shutdown().await.unwrap();
}

#[tokio::test]
async fn agent_deletion_prepared_child_stays_quiet_through_reads_until_cancel_or_commit() {
    let (_temp, store) = fixture();
    child(&store);
    store.set_archived("root", true).unwrap();
    let mut child = boblm_runner::RunningSession::start(store.clone(), CHILD, Arc::new(NeverSpawn))
        .await
        .unwrap();
    let handle = child.handle();
    handle.prepare_delete().await.unwrap();
    handle.prepare_delete().await.unwrap();
    assert!(handle.status().await.unwrap().archived);
    assert!(
        handle
            .rename("Should wait")
            .await
            .unwrap_err()
            .to_string()
            .contains("being deleted")
    );
    handle.cancel_prepared_deletion().await.unwrap();
    handle.rename("Allowed after refusal").await.unwrap();
    handle.prepare_delete().await.unwrap();
    handle.archive(false).await.unwrap();
    assert!(!handle.status().await.unwrap().archived);
    store.set_archived("root", true).unwrap();
    handle.prepare_delete().await.unwrap();
    store
        .delete_session_by_agent("root", &uuid::Uuid::new_v4().to_string(), "caller", "root")
        .unwrap();
    // A read arriving after commit uses the pre-deletion snapshot, never removed rows.
    assert!(handle.status().await.unwrap().archived);
    handle.delete().await.unwrap();
    child.wait().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn agent_deletion_prepared_child_exits_after_commit_without_the_coordinator() {
    let (_temp, store) = fixture();
    child(&store);
    store.set_archived("root", true).unwrap();
    let mut child = boblm_runner::RunningSession::start(store.clone(), CHILD, Arc::new(NeverSpawn))
        .await
        .unwrap();
    child.handle().prepare_delete().await.unwrap();
    store
        .delete_session_by_agent("root", &uuid::Uuid::new_v4().to_string(), "caller", "root")
        .unwrap();
    tokio::time::advance(boblm_tuning::USAGE_POLL_INTERVAL).await;
    child.wait().await.unwrap();
}

#[tokio::test]
async fn agent_deletion_retry_uses_the_receipt_after_commit_with_stale_runner_handles() {
    let (temp, store) = fixture();
    child(&store);
    store.set_archived("root", true).unwrap();
    let app = App::open(store.clone(), Arc::new(NeverSpawn), TOKEN.into())
        .await
        .unwrap();
    for id in ["root", CHILD] {
        app.handle_for_tests(id)
            .await
            .prepare_delete()
            .await
            .unwrap();
    }
    let request = uuid::Uuid::new_v4().to_string();
    // Simulate a commit whose actor acknowledgment never reached the coordinator.
    store
        .delete_session_by_agent("root", &request, "caller", "root")
        .unwrap();
    let router = app.router(Some(temp.path().into()));
    let reply = call(&router, "caller", "root", &request).await;
    assert_eq!(reply["result"]["isError"], false, "{reply}");
    assert_eq!(call(&router, "caller", "root", &request).await, reply);
    app.shutdown().await.unwrap();
}

/// A provider that counts how often it was started and shut down, and stays mid-turn.
#[derive(Clone, Default)]
struct Counting {
    input: Arc<Notify>,
    spawned: Arc<std::sync::atomic::AtomicUsize>,
    shutdowns: Arc<std::sync::atomic::AtomicUsize>,
}
#[async_trait]
impl DriverFactory for Counting {
    async fn spawn(&self, _: &Session) -> io::Result<Box<dyn Driver>> {
        self.spawned
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(Box::new(self.clone()))
    }
}
#[async_trait]
impl Driver for Counting {
    async fn send(&mut self, _: &str, _: &str, _: Option<Priority>) -> io::Result<()> {
        self.input.notify_one();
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
        self.shutdowns
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }
}
async fn start_turn(router: &axum::Router, counting: &Counting, id: &str) {
    let (status, reply) = command(
        router,
        "sendMessage",
        json!({"sessionId":id, "messageId":uuid::Uuid::new_v4().to_string(), "content":"Work on it"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    tokio::time::timeout(DELETION_TEST_DEADLINE, counting.input.notified())
        .await
        .expect("the fake provider should receive the message");
}
fn shutdowns(counting: &Counting) -> usize {
    counting.shutdowns.load(std::sync::atomic::Ordering::SeqCst)
}

#[tokio::test]
async fn deleting_an_active_chat_mid_turn_stops_its_provider_and_nothing_comes_back() {
    let (_temp, store) = fixture();
    let counting = Counting::default();
    let app = App::open(store.clone(), Arc::new(counting.clone()), TOKEN.into())
        .await
        .unwrap();
    let router = app.router(None);
    start_turn(&router, &counting, "target").await;
    assert!(!store.reader().unwrap().sessions().unwrap()[0].archived);
    let (status, reply) = command(&router, "deleteSession", json!({"sessionId":"target"})).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert_eq!(shutdowns(&counting), 1, "the provider was stopped");
    let reader = store.reader().unwrap();
    assert!(reader.session_deleted("target").unwrap());
    assert!(
        reader
            .sessions()
            .unwrap()
            .iter()
            .all(|session| session.id != "target")
    );
    let (_, list) = command(&router, "listSessions", json!({})).await;
    assert!(
        list["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .all(|session| session["sessionId"] != "target")
    );
    // The message is gone with the chat, and a late send finds nothing to deliver to.
    let (status, _) = command(
        &router,
        "sendMessage",
        json!({"sessionId":"target", "messageId":uuid::Uuid::new_v4().to_string(), "content":"again"}),
    )
    .await;
    assert_ne!(status, StatusCode::OK);
    assert_eq!(
        counting.spawned.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "no provider was started again"
    );
    app.shutdown().await.unwrap();
}

#[tokio::test]
async fn an_agent_deletes_an_active_root_and_its_unarchived_subagent() {
    let (temp, store) = fixture();
    child(&store);
    let counting = Counting::default();
    let app = App::open(store.clone(), Arc::new(counting.clone()), TOKEN.into())
        .await
        .unwrap();
    let router = app.router(Some(temp.path().into()));
    start_turn(&router, &counting, CHILD).await;
    let reply = call(&router, "caller", "root", &uuid::Uuid::new_v4().to_string()).await;
    assert_eq!(reply["result"]["isError"], false, "{reply}");
    let reader = store.reader().unwrap();
    assert!(reader.session_deleted("root").unwrap());
    assert!(reader.session_deleted(CHILD).unwrap());
    assert_eq!(shutdowns(&counting), 1, "the running subagent was stopped");
    // Other chats in the project are untouched.
    assert!(!reader.session_deleted("target").unwrap());
    app.shutdown().await.unwrap();
}

#[tokio::test]
async fn deleting_an_active_chat_keeps_the_owner_question_and_mid_handoff_refusals() {
    let (temp, store) = fixture();
    store
        .ask("question", "target", "Keep this?", &[], 3)
        .unwrap();
    let app = App::open(store.clone(), Arc::new(NeverSpawn), TOKEN.into())
        .await
        .unwrap();
    let router = app.router(Some(temp.path().into()));
    let refused = call(
        &router,
        "caller",
        "target",
        &uuid::Uuid::new_v4().to_string(),
    )
    .await;
    assert_eq!(refused["result"]["isError"], true, "{refused}");
    assert!(text(&refused).contains("unanswered owner question"));
    assert!(!store.reader().unwrap().session_deleted("target").unwrap());
    app.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_refused_deletion_of_a_mid_handoff_root_changes_nothing() {
    const SECOND: &str = "10000000-0000-4000-8000-000000000002";
    let (_temp, store) = fixture();
    child(&store);
    child_named(&store, SECOND);
    let counting = Counting::default();
    let app = App::open(store.clone(), Arc::new(counting.clone()), TOKEN.into())
        .await
        .unwrap();
    let router = app.router(None);
    start_turn(&router, &counting, CHILD).await;
    start_turn(&router, &counting, SECOND).await;
    for id in [CHILD, SECOND] {
        store
            .record_event(
                id,
                "agent_event",
                json!({"type":"result","subtype":"success"}),
                5,
            )
            .unwrap();
    }
    assert!(
        store
            .request_cross_handoff(
                "root",
                &boblm_store::HandoffDestination {
                    source_reset: 50,
                    agent: "codex".into(),
                    model: boblm_tuning::MODEL_GPT_6_2_SOL.into(),
                    effort: Some("high".into()),
                    account_key: boblm_tuning::CODEX_ACCOUNT_KEY_PLAN.into(),
                },
                6,
            )
            .unwrap(),
        "the root is mid-handoff"
    );
    let (status, reply) = command(&router, "deleteSession", json!({"sessionId":"root"})).await;
    assert_ne!(status, StatusCode::OK, "{reply}");
    assert!(
        reply["message"]
            .as_str()
            .unwrap_or_default()
            .contains("handing off"),
        "{reply}"
    );
    assert_eq!(shutdowns(&counting), 0, "no agent was stopped");
    let reader = store.reader().unwrap();
    for id in ["root", CHILD, SECOND] {
        assert!(!reader.session_deleted(id).unwrap(), "{id} still exists");
        assert!(reader.sessions().unwrap().iter().any(|s| s.id == id));
    }
    // The chats still take work: the refusal released every reservation.
    let (status, reply) = command(
        &router,
        "sendMessage",
        json!({"sessionId":CHILD, "messageId":uuid::Uuid::new_v4().to_string(), "content":"more"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    app.shutdown().await.unwrap();
}
