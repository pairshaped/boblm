//! `spawn_peer` with an explicit `account`: exact placement, no fallback, no handoff (ADR 0058).
use async_trait::async_trait;
use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use boblm_runner::{Driver, DriverFactory};
use boblm_server::app::App;
use boblm_store::{Session, Store};
use http_body_util::BodyExt;
use std::{
    io,
    sync::{Arc, Mutex},
};
use tower::ServiceExt;

const TOKEN: &str = "spawn-api-owner-token";
const API: &str = boblm_tuning::CODEX_ACCOUNT_KEY_API;

/// A fake child that accepts input and never emits an event.
struct Quiet {
    events: tokio::sync::mpsc::UnboundedReceiver<boblm_protocol::Event>,
    _keep: tokio::sync::mpsc::UnboundedSender<boblm_protocol::Event>,
}
#[async_trait]
impl Driver for Quiet {
    async fn send(
        &mut self,
        _: &str,
        _: &str,
        _: Option<boblm_protocol::Priority>,
    ) -> io::Result<()> {
        Ok(())
    }
    async fn next_event(&mut self) -> Option<boblm_protocol::Event> {
        self.events.recv().await
    }
    async fn configure(&mut self, _: &str, _: Option<&str>, _: Option<&str>) -> io::Result<()> {
        Ok(())
    }
    async fn abort(&mut self) -> io::Result<()> {
        Ok(())
    }
    async fn shutdown(&mut self) -> io::Result<()> {
        self.events.close();
        Ok(())
    }
}
/// Records the session each launch receives: the real launcher chooses its Codex home,
/// API key and provider overrides from that session's `account_key`.
#[derive(Default)]
struct Recording(Mutex<Vec<(String, String, Option<String>)>>);
#[async_trait]
impl DriverFactory for Recording {
    async fn spawn(&self, session: &Session) -> io::Result<Box<dyn Driver>> {
        self.0.lock().unwrap().push((
            session.agent.clone(),
            session.model.clone(),
            session.account_key.clone(),
        ));
        let (keep, events) = tokio::sync::mpsc::unbounded_channel();
        Ok(Box::new(Quiet {
            events,
            _keep: keep,
        }))
    }
}

struct Fixture {
    _temp: tempfile::TempDir,
    store: Store,
    app: Arc<App>,
    router: axum::Router,
    launches: Arc<Recording>,
}

async fn fixture() -> Fixture {
    let temp = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target")).unwrap();
    let store = Store::open(temp.path().join("spawn-api.sqlite")).unwrap();
    store
        .create_session("caller", temp.path().to_str().unwrap(), 1)
        .unwrap();
    let launches = Arc::new(Recording::default());
    let app = App::open(store.clone(), launches.clone(), TOKEN.into())
        .await
        .unwrap();
    app.set_claude_accounts_for_tests(
        &[
            boblm_tuning::CLAUDE_ACCOUNT_KEY_PLAN_A,
            boblm_tuning::CLAUDE_ACCOUNT_KEY_PLAN_B,
        ],
        &[boblm_tuning::CLAUDE_ACCOUNT_KEY_API_A],
    );
    app.set_api_keys_available_for_tests(Some(true));
    let router = app.router(Some(temp.path().into()));
    Fixture {
        _temp: temp,
        store,
        app,
        router,
        launches,
    }
}

async fn call(router: &axum::Router, name: &str, args: serde_json::Value) -> serde_json::Value {
    let capability = boblm_server::mcp::session_token(TOKEN, "caller");
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/mcp/caller")
                .header("Host", "127.0.0.1")
                .header("Authorization", format!("Bearer {capability}"))
                .header("Content-Type", "application/json")
                .header("Accept", "application/json, text/event-stream")
                .header("MCP-Protocol-Version", "2025-11-25")
                .body(Body::from(
                    serde_json::json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}})
                        .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap()
}

fn text(reply: &serde_json::Value) -> String {
    reply["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn args(id: u32, model: &str, account: Option<&str>) -> serde_json::Value {
    let mut value = serde_json::json!({
        "title": "API chat", "requestId": format!("00000000-0000-4000-8000-{id:012}"),
        "message": "work", "model": model, "effort": "high",
    });
    if let Some(account) = account {
        value["account"] = account.into();
    }
    value
}

fn session(store: &Store, id: u32) -> Option<Session> {
    let id = format!("00000000-0000-4000-8000-{id:012}");
    store
        .reader()
        .unwrap()
        .sessions()
        .unwrap()
        .into_iter()
        .find(|session| session.id == id)
}

/// An open API chat counted by the Luna API group cap.
fn open_api_chat(store: &Store, id: &str) {
    let project = store
        .reader()
        .unwrap()
        .sessions()
        .unwrap()
        .into_iter()
        .find_map(|session| session.project_id)
        .unwrap();
    store
        .create_session_in(boblm_store::NewSession {
            id,
            project_id: &project,
            name: "",
            agent: "codex",
            model: boblm_tuning::MODEL_GPT_6_LUNA,
            effort: Some("xhigh"),
            speed: None,
            created_at: 2,
        })
        .unwrap();
    store.set_claude_account_key(id, API).unwrap();
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

#[tokio::test]
async fn an_explicit_codex_api_spawn_is_pinned_and_launches_with_that_account() {
    let f = fixture().await;
    let reply = call(&f.router, "spawn_peer", args(1, "gpt-6-luna", Some(API))).await;
    assert_eq!(reply["result"]["isError"], false, "{}", text(&reply));
    let stored = session(&f.store, 1).unwrap();
    assert_eq!(stored.account_key.as_deref(), Some(API));
    assert!(
        f.store
            .reader()
            .unwrap()
            .is_account_pinned(&stored.id)
            .unwrap()
    );
    assert_eq!(
        boblm_tuning::provider_group("codex", &stored.model, stored.account_key.as_deref()),
        Some(boblm_tuning::ProviderGroup::LunaApi)
    );
    for _ in 0..50 {
        if !f.launches.0.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(
        *f.launches.0.lock().unwrap(),
        vec![("codex".into(), "gpt-6-luna".into(), Some(API.into()))]
    );
    let receipt = f
        .store
        .reader()
        .unwrap()
        .peer_spawn_receipt("00000000-0000-4000-8000-000000000001")
        .unwrap()
        .unwrap();
    assert!(receipt.arguments.contains("\"account\":\"codex-api\""));
    f.app.shutdown().await.unwrap();
}

#[tokio::test]
async fn every_provider_account_accepts_its_own_models_and_pins_the_chat() {
    let f = fixture().await;
    let cases = [
        ("gpt-6.2-sol", "codex-api", Some("codex-api")),
        ("gpt-6.3-astra", "codex-plan", Some("codex-plan")),
        ("sonnet", "claude-plan-b", Some("claude-plan-b")),
        ("opus", "claude-plan-a", Some("claude-plan-a")),
        ("haiku", "claude-api-a", Some("claude-api-a")),
        ("fable", "claude-api-a", Some("claude-api-a")),
        ("dsf", "deepinfra", None),
        ("dsf-fw", "fireworks", None),
    ];
    for (index, (model, account, stored_key)) in cases.into_iter().enumerate() {
        let id = index as u32 + 1;
        let effort = if model == "dsf" || model == "dsf-fw" {
            "medium"
        } else {
            "high"
        };
        let mut request = args(id, model, Some(account));
        request["effort"] = effort.into();
        let reply = call(&f.router, "spawn_peer", request).await;
        assert_eq!(
            reply["result"]["isError"],
            false,
            "{model} on {account}: {}",
            text(&reply)
        );
        let stored = session(&f.store, id).unwrap();
        assert_eq!(stored.account_key.as_deref(), stored_key, "{model}");
        assert!(
            f.store
                .reader()
                .unwrap()
                .is_account_pinned(&stored.id)
                .unwrap()
        );
    }
    f.app.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_spawn_without_an_account_keeps_todays_routing_and_is_not_pinned() {
    let f = fixture().await;
    let reply = call(&f.router, "spawn_peer", args(1, "gpt-6-luna", None)).await;
    assert_eq!(reply["result"]["isError"], false, "{}", text(&reply));
    let stored = session(&f.store, 1).unwrap();
    assert_eq!(stored.account_key, None);
    assert!(
        !f.store
            .reader()
            .unwrap()
            .is_account_pinned(&stored.id)
            .unwrap()
    );
    let receipt = f
        .store
        .reader()
        .unwrap()
        .peer_spawn_receipt(&stored.id)
        .unwrap()
        .unwrap();
    assert!(!receipt.arguments.contains("account"));
    f.app.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_mismatched_account_names_the_accounts_that_can_run_the_model() {
    let f = fixture().await;
    let cases = [
        (
            args(1, "gpt-6.2-sol", Some("claude-plan-a")),
            "codex-plan, codex-api",
        ),
        (
            args(2, "sonnet", Some("codex-api")),
            "claude-plan-a, claude-plan-b, claude-api-a, claude-api-b",
        ),
        (args(3, "dsf", Some("fireworks")), "deepinfra"),
        (
            args(4, "gpt-6-luna", Some("openai-api")),
            "codex-plan, codex-api",
        ),
    ];
    for (arguments, expected) in cases {
        let reply = call(&f.router, "spawn_peer", arguments).await;
        assert_eq!(reply["result"]["isError"], true);
        assert!(text(&reply).contains(expected), "{}", text(&reply));
    }
    f.app.set_role_subagents_enabled_for_tests(true);
    let reply = call(
        &f.router,
        "spawn_peer",
        serde_json::json!({"title":"Planner","requestId":"00000000-0000-4000-8000-000000000009",
            "message":"plan","role":"planner","account":"codex-plan"}),
    )
    .await;
    assert_eq!(reply["result"]["isError"], true);
    assert!(text(&reply).contains("explicit model"), "{}", text(&reply));
    assert_eq!(f.store.reader().unwrap().sessions().unwrap().len(), 1);
    f.app.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_disabled_account_or_a_missing_api_key_refuses_the_spawn() {
    let f = fixture().await;
    // Claude plan B is enabled in the fixture; API B is not.
    let reply = call(
        &f.router,
        "spawn_peer",
        args(1, "sonnet", Some("claude-api-b")),
    )
    .await;
    assert_eq!(reply["result"]["isError"], true);
    assert!(text(&reply).contains("not enabled"), "{}", text(&reply));
    assert!(text(&reply).contains("claude-api-a"), "{}", text(&reply));

    f.app.set_api_keys_available_for_tests(Some(false));
    for (id, model, account) in [(2, "gpt-6-luna", API), (3, "haiku", "claude-api-a")] {
        let reply = call(&f.router, "spawn_peer", args(id, model, Some(account))).await;
        assert_eq!(reply["result"]["isError"], true);
        let message = text(&reply);
        assert!(message.contains("API key"), "{message}");
        assert!(message.contains("omit account"), "{message}");
        assert!(session(&f.store, id).is_none());
    }
    // A plan account needs no key.
    let reply = call(
        &f.router,
        "spawn_peer",
        args(4, "sonnet", Some("claude-plan-b")),
    )
    .await;
    assert_eq!(reply["result"]["isError"], false, "{}", text(&reply));
    f.app.shutdown().await.unwrap();
}

#[tokio::test]
async fn the_luna_api_group_cap_still_refuses_an_explicit_spawn() {
    let f = fixture().await;
    for index in 0..boblm_tuning::ProviderGroup::LunaApi.cap() {
        open_api_chat(&f.store, &format!("api-{index}"));
    }
    let reply = call(&f.router, "spawn_peer", args(1, "gpt-6-luna", Some(API))).await;
    assert_eq!(reply["result"]["isError"], true);
    let message = text(&reply);
    assert!(message.contains("OpenAI API group"), "{message}");
    assert!(message.contains("archive_peer"), "{message}");
    assert!(session(&f.store, 1).is_none());
    // The plan has its own cap.
    let plan = call(
        &f.router,
        "spawn_peer",
        args(2, "gpt-6-luna", Some("codex-plan")),
    )
    .await;
    assert_eq!(plan["result"]["isError"], false, "{}", text(&plan));
    f.app.shutdown().await.unwrap();
}

#[tokio::test]
async fn routing_policy_does_not_apply_to_an_explicit_account() {
    let f = fixture().await;
    // The API token budget is spent and the routing step is marked exhausted: regular
    // routing would refuse both, but a named account is placed exactly where asked.
    open_api_chat(&f.store, "api-0");
    let budget =
        (boblm_tuning::OPENAI_API_TPM_LIMIT as f64 * boblm_tuning::OPENAI_API_TPM_BUDGET) as u64;
    f.store
        .record_event(
            "api-0",
            "agent_event",
            serde_json::json!({"type":"token_usage","model":"gpt-6-luna","input_tokens":budget,
                "cached_input_tokens":0,"cache_write_input_tokens":0,"output_tokens":0}),
            now_ms(),
        )
        .unwrap();
    f.store
        .mark_role_step_exhausted(
            boblm_tuning::StepId::ReviewerOpenAiApi,
            now_ms() / 1000 + 3600,
            now_ms() / 1000,
            "quota",
        )
        .unwrap();
    let reply = call(&f.router, "spawn_peer", args(1, "gpt-6-luna", Some(API))).await;
    assert_eq!(reply["result"]["isError"], false, "{}", text(&reply));
    assert_eq!(
        session(&f.store, 1).unwrap().account_key.as_deref(),
        Some(API)
    );
    f.app.shutdown().await.unwrap();
}

#[tokio::test]
async fn an_identical_retry_keeps_its_placement_and_a_changed_account_conflicts() {
    let f = fixture().await;
    let first = call(&f.router, "spawn_peer", args(1, "gpt-6-luna", Some(API))).await;
    assert_eq!(first["result"]["isError"], false, "{}", text(&first));
    // Even with the key now unavailable, the retry returns the stored child.
    f.app.set_api_keys_available_for_tests(Some(false));
    let retry = call(&f.router, "spawn_peer", args(1, "gpt-6-luna", Some(API))).await;
    assert_eq!(retry["result"]["isError"], false, "{}", text(&retry));
    let report: serde_json::Value = serde_json::from_str(&text(&retry)).unwrap();
    assert_eq!(report["alreadyAccepted"], true);
    for changed in [Some("codex-plan"), None] {
        let reply = call(&f.router, "spawn_peer", args(1, "gpt-6-luna", changed)).await;
        assert_eq!(reply["result"]["isError"], true);
    }
    let stored = session(&f.store, 1).unwrap();
    assert_eq!(stored.account_key.as_deref(), Some(API));
    assert!(
        f.store
            .reader()
            .unwrap()
            .is_account_pinned(&stored.id)
            .unwrap()
    );
    f.app.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_pi_account_needs_its_provider_key_and_every_api_model_counts_against_its_group() {
    let f = fixture().await;
    f.app.set_api_keys_available_for_tests(Some(false));
    for (id, model, account) in [(1, "dsf", "deepinfra"), (2, "dsf-fw", "fireworks")] {
        let mut request = args(id, model, Some(account));
        request["effort"] = "medium".into();
        let reply = call(&f.router, "spawn_peer", request).await;
        assert_eq!(reply["result"]["isError"], true, "{model}");
        assert!(text(&reply).contains("API key"), "{}", text(&reply));
        assert!(session(&f.store, id).is_none());
    }
    f.app.set_api_keys_available_for_tests(Some(true));
    let mut request = args(3, "dsf", Some("deepinfra"));
    request["effort"] = "medium".into();
    assert_eq!(
        call(&f.router, "spawn_peer", request).await["result"]["isError"],
        false
    );

    // A non-Luna model on the OpenAI API account fills the same group as Luna.
    for index in 0..boblm_tuning::ProviderGroup::LunaApi.cap() {
        open_api_chat(&f.store, &format!("api-{index}"));
    }
    let reply = call(&f.router, "spawn_peer", args(4, "gpt-6.2-sol", Some(API))).await;
    assert_eq!(reply["result"]["isError"], true);
    assert!(
        text(&reply).contains("OpenAI API group"),
        "{}",
        text(&reply)
    );
    f.app.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_long_account_value_is_cut_and_the_refusal_ends_with_a_next_step() {
    let f = fixture().await;
    let long = "x".repeat(200);
    let reply = call(&f.router, "spawn_peer", args(1, "sonnet", Some(&long))).await;
    assert_eq!(reply["result"]["isError"], true);
    let message = text(&reply);
    assert!(!message.contains(&long), "{message}");
    assert!(message.contains("..."), "{message}");
    assert!(
        message.ends_with("omit account for normal routing."),
        "{message}"
    );
    f.app.shutdown().await.unwrap();
}
