//! Fake local endpoints exercise both web tools end to end. No real provider or page is
//! contacted; the credential test runs the real `sops` and `age-keygen` with a throwaway key.
use axum::{
    Router,
    body::Bytes,
    http::{HeaderMap, Request, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use boblm_runner::{Driver, DriverFactory};
use boblm_server::{
    app::App,
    web::{self, AddressPolicy},
};
use boblm_store::{Session, Store};
use http_body_util::BodyExt;
use serde_json::json;
use std::{
    io,
    net::{IpAddr, Ipv4Addr},
    sync::Arc,
    time::Duration,
};
use tower::ServiceExt;

/// Start a fake server on a loopback port and return its base URL. The task is aborted by
/// the caller at the end of the test.
async fn serve(router: Router) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    (format!("http://{address}"), handle)
}

/// A fake Messages API reply that echoes the request shape it was sent, with two cited
/// sources, one duplicate citation and one uncited search result.
async fn messages_ok(headers: HeaderMap, body: Bytes) -> Response {
    let request: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
    let model = request["model"].as_str().unwrap_or("missing").to_owned();
    let tool = request["tools"][0]["type"]
        .as_str()
        .unwrap_or("missing")
        .to_owned();
    let max_uses = request["tools"][0]["max_uses"].as_u64();
    let key = headers
        .get("x-api-key")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("missing")
        .to_owned();
    let version = headers
        .get("anthropic-version")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("missing")
        .to_owned();
    let reply = json!({
        "stop_reason": "end_turn",
        "content": [
            {"type":"thinking","thinking":"","signature":"x"},
            {"type":"server_tool_use","id":"srvtoolu_1","name":"web_search","input":{"query":"x"}},
            {"type":"web_search_tool_result","tool_use_id":"srvtoolu_1","content":[
                {"type":"web_search_result","url":"https://a.test/","title":"A"},
                {"type":"web_search_result","url":"https://c.test/","title":"C"}
            ]},
            {"type":"text","text":format!("model={model} tool={tool} max_uses={max_uses:?} key={key} version={version} "),
             "citations":[
                {"type":"web_search_result_location","url":"https://b.test/","title":"B","cited_text":"t"},
                {"type":"web_search_result_location","url":"https://a.test/","title":"A","cited_text":"t"}
             ]},
            {"type":"text","text":"answer","citations":[
                {"type":"web_search_result_location","url":"https://b.test/","title":"Duplicate","cited_text":"t"}
            ]}
        ]
    });
    (
        [(header::CONTENT_TYPE, "application/json")],
        reply.to_string(),
    )
        .into_response()
}

async fn messages_provider_error() -> Response {
    let body = json!({"type":"error","error":{"type":"invalid_request_error","message":"Your credit balance is too low"}});
    (
        StatusCode::BAD_REQUEST,
        [(header::CONTENT_TYPE, "application/json")],
        body.to_string(),
    )
        .into_response()
}

async fn messages_tool_error() -> Response {
    let reply = json!({"stop_reason":"end_turn","content":[
        {"type":"server_tool_use","id":"srvtoolu_1","name":"web_search","input":{"query":"x"}},
        {"type":"web_search_tool_result","tool_use_id":"srvtoolu_1",
         "content":{"type":"web_search_tool_result_error","error_code":"too_many_requests"}},
        {"type":"text","text":"unused"}
    ]});
    (
        [(header::CONTENT_TYPE, "application/json")],
        reply.to_string(),
    )
        .into_response()
}

async fn messages_no_search() -> Response {
    let reply = json!({"stop_reason":"end_turn","content":[{"type":"text","text":"from memory"}]});
    (
        [(header::CONTENT_TYPE, "application/json")],
        reply.to_string(),
    )
        .into_response()
}

async fn slow() -> Response {
    tokio::time::sleep(Duration::from_secs(3)).await;
    "late".into_response()
}

async fn search_fake(router: Router, timeout: Duration) -> Result<serde_json::Value, String> {
    let (base, server) = serve(router).await;
    let result = web::search(
        "rust language",
        "test-key",
        &format!("{base}/v1/messages"),
        timeout,
    )
    .await;
    server.abort();
    result
}

#[tokio::test]
async fn web_search_returns_the_answer_and_deduplicated_sources() {
    let value = search_fake(
        Router::new().route("/v1/messages", post(messages_ok)),
        Duration::from_secs(5),
    )
    .await
    .unwrap();
    assert_eq!(value["query"], "rust language");
    let answer = value["answer"].as_str().unwrap();
    assert!(answer.contains(&format!("model={}", boblm_tuning::WEB_SEARCH_MODEL)));
    assert!(answer.contains(&format!("tool={}", boblm_tuning::WEB_SEARCH_TOOL_TYPE)));
    assert!(answer.contains(&format!(
        "max_uses=Some({})",
        boblm_tuning::WEB_SEARCH_MAX_USES
    )));
    assert!(answer.contains("key=test-key"));
    assert!(answer.contains(&format!("version={}", boblm_tuning::WEB_SEARCH_API_VERSION)));
    assert!(answer.ends_with("answer"));
    assert_eq!(value["searchCalls"], 1);
    let sources = value["sources"].as_array().unwrap();
    let urls: Vec<&str> = sources.iter().map(|s| s["url"].as_str().unwrap()).collect();
    assert_eq!(
        urls,
        ["https://b.test/", "https://a.test/", "https://c.test/"]
    );
    assert_eq!(sources[0]["title"], "B");
}

#[tokio::test]
async fn web_search_reports_a_provider_error_with_its_reason() {
    let error = search_fake(
        Router::new().route("/v1/messages", post(messages_provider_error)),
        Duration::from_secs(5),
    )
    .await
    .unwrap_err();
    assert!(error.contains("Claude refused"), "{error}");
    assert!(error.contains("400"), "{error}");
    assert!(error.contains("credit balance"), "{error}");
}

/// Account A's key is out of credit, B's works, C's is refused as invalid, D's hits a
/// per-minute limit worded as a quota, and E's gets a 402. Each call records the key it used.
async fn messages_by_key(
    axum::extract::State(calls): axum::extract::State<Arc<std::sync::Mutex<Vec<String>>>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let key = headers
        .get("x-api-key")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("missing")
        .to_owned();
    calls.lock().unwrap().push(key.clone());
    let refusal = |status: StatusCode, kind: &str, message: &str| {
        (
            status,
            [(header::CONTENT_TYPE, "application/json")],
            json!({"type":"error","error":{"type":kind,"message":message}}).to_string(),
        )
            .into_response()
    };
    match key.as_str() {
        "key-a" => messages_provider_error().await,
        "key-d" => refusal(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limit_error",
            "Requests per minute quota reached, retry in 20 seconds",
        ),
        "key-e" => refusal(StatusCode::PAYMENT_REQUIRED, "billing_error", "Payment required"),
        "key-c" => (
            StatusCode::UNAUTHORIZED,
            [(header::CONTENT_TYPE, "application/json")],
            json!({"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}).to_string(),
        )
            .into_response(),
        _ => messages_ok(headers, body).await,
    }
}

async fn search_accounts_fake(
    store: &Store,
    accounts: &[&'static str],
) -> (Result<serde_json::Value, String>, Vec<String>) {
    let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
    let (base, server) = serve(
        Router::new()
            .route("/v1/messages", post(messages_by_key))
            .with_state(calls.clone()),
    )
    .await;
    let result = web::search_accounts(
        store,
        accounts,
        "rust language",
        &format!("{base}/v1/messages"),
        Duration::from_secs(5),
        |account| async move {
            Ok(match account {
                API_A => "key-a",
                API_B => "key-b",
                "claude-api-d" => "key-d",
                "claude-api-e" => "key-e",
                _ => "key-c",
            }
            .to_owned())
        },
    )
    .await;
    server.abort();
    let calls = calls.lock().unwrap().clone();
    (result, calls)
}

const API_A: &str = boblm_tuning::CLAUDE_ACCOUNT_KEY_API_A;
const API_B: &str = boblm_tuning::CLAUDE_ACCOUNT_KEY_API_B;

fn search_store() -> (tempfile::TempDir, Store) {
    let temp = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target")).unwrap();
    let store = Store::open(temp.path().join("web.sqlite")).unwrap();
    (temp, store)
}

#[tokio::test]
async fn web_search_moves_to_the_next_api_account_when_one_is_out_of_credit() {
    let (_temp, store) = search_store();
    let accounts = &[API_A, API_B];
    let (result, calls) = search_accounts_fake(&store, accounts).await;
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(calls, ["key-a", "key-b"]);
    let marks = store
        .reader()
        .unwrap()
        .claude_account_exhaustions()
        .unwrap();
    assert!(marks.iter().any(|(key, _)| key == API_A), "{marks:?}");
    // The mark is shared with reviewer routing, so the next search skips A entirely.
    let (result, calls) = search_accounts_fake(&store, accounts).await;
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(calls, ["key-b"]);
}

#[tokio::test]
async fn web_search_reports_when_every_api_account_is_out_of_credit() {
    let (_temp, store) = search_store();
    let (result, calls) = search_accounts_fake(&store, &[API_A]).await;
    let error = result.unwrap_err();
    assert!(error.contains("credit balance"), "{error}");
    assert_eq!(calls, ["key-a"]);
    let (result, calls) = search_accounts_fake(&store, &[API_A]).await;
    let error = result.unwrap_err();
    assert!(error.contains("Every Claude API account"), "{error}");
    assert!(calls.is_empty(), "{calls:?}");
}

#[tokio::test]
async fn web_search_does_not_hide_a_non_credit_failure_behind_the_next_account() {
    let (_temp, store) = search_store();
    let (result, calls) = search_accounts_fake(&store, &["claude-api-c", API_B]).await;
    let error = result.unwrap_err();
    assert!(error.contains("401"), "{error}");
    assert_eq!(calls, ["key-c"]);
    assert!(
        store
            .reader()
            .unwrap()
            .claude_account_exhaustions()
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn web_search_treats_a_402_as_out_of_credit_and_moves_on() {
    let (_temp, store) = search_store();
    let (result, calls) = search_accounts_fake(&store, &["claude-api-e", API_B]).await;
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(calls, ["key-e", "key-b"]);
    let marks = store
        .reader()
        .unwrap()
        .claude_account_exhaustions()
        .unwrap();
    assert!(
        marks.iter().any(|(key, _)| key == "claude-api-e"),
        "{marks:?}"
    );
}

#[tokio::test]
async fn web_search_never_marks_an_account_for_a_per_minute_limit_worded_as_a_quota() {
    let (_temp, store) = search_store();
    let (result, calls) = search_accounts_fake(&store, &["claude-api-d", API_B]).await;
    let error = result.unwrap_err();
    assert!(error.contains("429"), "{error}");
    assert_eq!(calls, ["key-d"]);
    assert!(
        store
            .reader()
            .unwrap()
            .claude_account_exhaustions()
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn web_search_keeps_an_earlier_credit_refusal_when_a_later_account_fails_otherwise() {
    let (_temp, store) = search_store();
    let (result, calls) = search_accounts_fake(&store, &[API_A, "claude-api-c"]).await;
    let error = result.unwrap_err();
    assert!(error.contains("401"), "{error}");
    assert!(error.contains("credit balance"), "{error}");
    assert_eq!(calls, ["key-a", "key-c"]);
}

#[tokio::test]
async fn web_search_turns_a_server_tool_error_object_into_an_error() {
    let error = search_fake(
        Router::new().route("/v1/messages", post(messages_tool_error)),
        Duration::from_secs(5),
    )
    .await
    .unwrap_err();
    assert!(error.contains("web search tool failed"), "{error}");
    assert!(error.contains("too_many_requests"), "{error}");
}

#[tokio::test]
async fn web_search_rejects_an_answer_given_without_a_search() {
    let error = search_fake(
        Router::new().route("/v1/messages", post(messages_no_search)),
        Duration::from_secs(5),
    )
    .await
    .unwrap_err();
    assert!(error.contains("without running a web search"), "{error}");
}

#[tokio::test]
async fn web_search_stops_at_the_timeout() {
    let error = search_fake(
        Router::new().route("/v1/messages", post(slow)),
        Duration::from_millis(150),
    )
    .await
    .unwrap_err();
    assert!(error.contains("did not answer"), "{error}");
}

#[tokio::test]
async fn web_search_rejects_an_empty_query_without_calling_the_provider() {
    let error = web::search(
        "   ",
        "test-key",
        "http://127.0.0.1:1/v1/messages",
        Duration::from_secs(1),
    )
    .await
    .unwrap_err();
    assert!(error.contains("non-empty query"), "{error}");
}

async fn page_html() -> Response {
    let body = "<html><head><title>Example &amp; Co</title></head><body><h1>Hello</h1>\
        <p>World <a href=\"https://x.test/\">link</a></p><script>ignore()</script></body></html>";
    ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], body).into_response()
}

async fn page_text() -> Response {
    ([(header::CONTENT_TYPE, "text/plain")], "plain body").into_response()
}

async fn page_big() -> Response {
    let body = "a".repeat(boblm_tuning::WEB_FETCH_MAX_BYTES + 1024);
    ([(header::CONTENT_TYPE, "text/plain")], body).into_response()
}

async fn page_image() -> Response {
    ([(header::CONTENT_TYPE, "image/png")], vec![0u8, 1, 2, 3]).into_response()
}

async fn redirect_to_private() -> Response {
    (
        StatusCode::FOUND,
        [(header::LOCATION, "http://10.9.8.7/secret")],
    )
        .into_response()
}

async fn fetch_from_fake(url: &str, timeout: Duration) -> Result<serde_json::Value, String> {
    web::fetch_with(url, timeout, AddressPolicy::allow_loopback_for_tests()).await
}

#[tokio::test]
async fn web_fetch_converts_html_to_readable_text() {
    let (base, server) = serve(Router::new().route("/page", get(page_html))).await;
    let value = fetch_from_fake(&format!("{base}/page"), Duration::from_secs(5))
        .await
        .unwrap();
    assert_eq!(value["title"], "Example & Co");
    assert_eq!(value["contentType"], "text/html");
    assert_eq!(value["truncated"], false);
    let content = value["content"].as_str().unwrap();
    assert!(content.contains("Hello"));
    assert!(content.contains("[link](https://x.test/)"));
    assert!(!content.contains("ignore()"));
    server.abort();
}

#[tokio::test]
async fn web_fetch_returns_plain_text_unchanged() {
    let (base, server) = serve(Router::new().route("/text", get(page_text))).await;
    let value = fetch_from_fake(&format!("{base}/text"), Duration::from_secs(5))
        .await
        .unwrap();
    assert_eq!(value["content"], "plain body");
    assert_eq!(value["contentType"], "text/plain");
    server.abort();
}

#[tokio::test]
async fn web_fetch_refuses_an_oversized_page() {
    let (base, server) = serve(Router::new().route("/big", get(page_big))).await;
    let error = fetch_from_fake(&format!("{base}/big"), Duration::from_secs(30))
        .await
        .unwrap_err();
    assert!(error.contains("larger than"), "{error}");
    assert!(error.contains("byte limit"), "{error}");
    server.abort();
}

#[tokio::test]
async fn web_fetch_refuses_non_text_content() {
    let (base, server) = serve(Router::new().route("/image", get(page_image))).await;
    let error = fetch_from_fake(&format!("{base}/image"), Duration::from_secs(5))
        .await
        .unwrap_err();
    assert!(error.contains("image/png"), "{error}");
    assert!(error.contains("cannot read as text"), "{error}");
    server.abort();
}

#[tokio::test]
async fn web_fetch_refuses_a_bad_url_scheme() {
    let error = web::fetch("ftp://example.com/file", Duration::from_secs(5))
        .await
        .unwrap_err();
    assert!(error.contains("http and https"), "{error}");
    assert!(error.contains("ftp"), "{error}");
}

#[tokio::test]
async fn web_fetch_stops_at_the_timeout() {
    let (base, server) = serve(Router::new().route("/slow", get(slow))).await;
    let error = fetch_from_fake(&format!("{base}/slow"), Duration::from_millis(150))
        .await
        .unwrap_err();
    assert!(error.contains("did not answer"), "{error}");
    server.abort();
}

#[tokio::test]
async fn web_fetch_refuses_a_loopback_url() {
    let error = web::fetch("http://127.0.0.1:1/", Duration::from_secs(1))
        .await
        .unwrap_err();
    assert!(error.contains("local or private"), "{error}");
    assert!(error.contains("127.0.0.1"), "{error}");
    assert!(error.contains("loopback"), "{error}");
}

#[tokio::test]
async fn web_fetch_refuses_a_hostname_that_resolves_to_loopback() {
    let policy = AddressPolicy::PUBLIC_ONLY
        .resolve_for_tests("public-looking.example", IpAddr::V4(Ipv4Addr::LOCALHOST));
    let error = web::fetch_with(
        "http://public-looking.example/page",
        Duration::from_secs(1),
        policy,
    )
    .await
    .unwrap_err();
    assert!(error.contains("local or private"), "{error}");
    assert!(error.contains("public-looking.example"), "{error}");
    assert!(error.contains("resolves to 127.0.0.1"), "{error}");
    assert!(error.contains("loopback"), "{error}");
}

#[tokio::test]
async fn web_fetch_refuses_a_redirect_to_a_private_address() {
    let (base, server) = serve(Router::new().route("/go", get(redirect_to_private))).await;
    let error = fetch_from_fake(&format!("{base}/go"), Duration::from_secs(5))
        .await
        .unwrap_err();
    assert!(error.contains("local or private"), "{error}");
    assert!(error.contains("10.9.8.7"), "{error}");
    assert!(error.contains("private"), "{error}");
    server.abort();
}

struct NeverSpawn;
#[async_trait::async_trait]
impl DriverFactory for NeverSpawn {
    async fn spawn(&self, _: &Session) -> io::Result<Box<dyn Driver>> {
        panic!("web tools must not start an agent")
    }
}

#[tokio::test]
async fn mcp_lists_both_web_tools_for_every_caller() {
    let temp = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target")).unwrap();
    let store = Store::open(temp.path().join("web.sqlite")).unwrap();
    store.create_session("caller", "/caller", 1).unwrap();
    let token = "web-test-owner-token-only";
    let app = App::open(store, Arc::new(NeverSpawn), token.into())
        .await
        .unwrap();
    let router = app.router(Some(temp.path().into()));
    let capability = boblm_server::mcp::session_token(token, "caller");
    let response = router
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/mcp/caller")
                .header("Host", "127.0.0.1")
                .header("Authorization", format!("Bearer {capability}"))
                .header("Content-Type", "application/json")
                .header("Accept", "application/json, text/event-stream")
                .header("MCP-Protocol-Version", "2025-11-25")
                .body(axum::body::Body::from(
                    r#"{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let names: Vec<&str> = value["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert!(names.contains(&"web_search"), "{names:?}");
    assert!(names.contains(&"web_fetch"), "{names:?}");
    app.shutdown().await.unwrap();
}

/// A missing Claude API key must produce a plain-English error that names the key and file and
/// never echoes a value. Runs the real sops and age-keygen with a throwaway identity.
#[tokio::test]
async fn web_search_reports_a_missing_claude_key_without_echoing_secrets() {
    use std::{io::Write, process::Stdio};
    let dir = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target")).unwrap();
    let identity = dir.path().join("age.txt");
    let keygen = std::process::Command::new("age-keygen")
        .arg("-o")
        .arg(&identity)
        .output()
        .unwrap();
    assert!(keygen.status.success());
    let public = String::from_utf8(keygen.stderr)
        .unwrap()
        .split_whitespace()
        .find(|s| s.starts_with("age1"))
        .unwrap()
        .to_owned();
    // SAFETY: this is the only test in the binary that starts a SOPS command.
    unsafe {
        std::env::set_var("SOPS_AGE_KEY_FILE", &identity);
    }
    let file = dir.path().join("keys.json");
    let mut encrypt = std::process::Command::new("sops")
        .args([
            "encrypt",
            "--input-type",
            "json",
            "--output-type",
            "json",
            "--age",
            &public,
            "/dev/stdin",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    encrypt
        .stdin
        .take()
        .unwrap()
        .write_all(br#"{"DEEPINFRA_API_KEY":"fictional-provider-value"}"#)
        .unwrap();
    let encrypted = encrypt.wait_with_output().unwrap();
    assert!(encrypted.status.success());
    std::fs::write(&file, encrypted.stdout).unwrap();
    let key: Vec<String> = vec!["ANTHROPIC_API_KEY_A".into()];
    let error = boblm_server::secrets::read_secret_labeled(
        file.to_str().unwrap(),
        &key,
        dir.path(),
        "the Claude API key for account A",
        "CLAUDE_API_SOPS_KEY_A in crates/tuning",
    )
    .await
    .err()
    .unwrap();
    assert!(error.contains("ANTHROPIC_API_KEY_A"), "{error}");
    assert!(error.contains("keys.json"), "{error}");
    assert!(!error.contains("fictional-provider-value"), "{error}");
}
