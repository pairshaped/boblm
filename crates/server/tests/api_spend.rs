//! Fake local endpoints exercise the OpenAI cost report end to end. No real provider is
//! contacted and no real key is read; the keys here are made up.
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
};
use boblm_server::api_spend::{self, ACCOUNT, Reported};
use boblm_store::Store;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

const ADMIN: &str = "sk-admin-test-secret";
const MODEL_KEY: &str = "sk-svcacct-aaaa-bbbb-XYMA";
const OWN_KEY: &str = "key_own";
const OTHER_KEY: &str = "key_other";

/// What the fake provider saw and what it will answer.
#[derive(Default)]
struct Fake {
    /// `(path, query)` of every request, in order.
    requests: Mutex<Vec<(String, HashMap<String, String>)>>,
    /// Authorization headers seen.
    auth: Mutex<Vec<String>>,
    /// Status for the key listings, when not 200.
    listing_status: Mutex<Option<StatusCode>>,
    /// Status for the costs request, when not 200.
    costs_status: Mutex<Option<StatusCode>>,
    /// Serve the costs in two pages.
    paged: Mutex<bool>,
    /// Replace the error message (default `MESSAGE`) and request ID (default `REQUEST_ID`).
    error_message: Mutex<Option<String>>,
    request_id: Mutex<Option<String>>,
    /// Replace the costs reply body.
    costs_body: Mutex<Option<Value>>,
    /// Replace the key listing reply body.
    listing_body: Mutex<Option<Value>>,
}

/// What the fake provider says in an error body, and the request ID it sends.
const MESSAGE: &str =
    "You exceeded your current quota, please check your plan and billing details.";
const REQUEST_ID: &str = "req_abc123";

type Shared = Arc<Fake>;

fn record(fake: &Fake, path: &str, query: &HashMap<String, String>, headers: &HeaderMap) {
    fake.requests
        .lock()
        .unwrap()
        .push((path.to_owned(), query.clone()));
    fake.auth.lock().unwrap().push(
        headers
            .get("authorization")
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_owned(),
    );
}

fn error_reply(fake: &Fake, status: StatusCode) -> Response {
    let message = fake
        .error_message
        .lock()
        .unwrap()
        .clone()
        .unwrap_or_else(|| MESSAGE.to_owned());
    let id = fake
        .request_id
        .lock()
        .unwrap()
        .clone()
        .unwrap_or_else(|| REQUEST_ID.to_owned());
    let mut reply = (status, Json(json!({"error": {"message": message}}))).into_response();
    if let Ok(value) = axum::http::HeaderValue::from_str(&id) {
        reply.headers_mut().insert("x-request-id", value);
    }
    reply
}

async fn projects(
    State(fake): State<Shared>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    record(&fake, "projects", &query, &headers);
    if let Some(status) = *fake.listing_status.lock().unwrap() {
        return (
            status,
            Json(json!({"error": {"message": "listing refused"}})),
        )
            .into_response();
    }
    if let Some(body) = fake.listing_body.lock().unwrap().clone() {
        return Json(body).into_response();
    }
    Json(json!({"data": [{"id": "proj_1"}], "has_more": false})).into_response()
}

async fn keys(
    State(fake): State<Shared>,
    Path(project): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    record(&fake, &format!("keys:{project}"), &query, &headers);
    Json(json!({"data": [
        {"id": OTHER_KEY, "redacted_value": "sk-svcac*****DUsA"},
        {"id": OWN_KEY, "redacted_value": "sk-svcac*****XYMA"},
    ], "has_more": false}))
    .into_response()
}

fn result(key: Option<&str>, value: f64) -> Value {
    json!({"object": "organization.costs.result", "amount": {"currency": "usd", "value": value},
        "api_key_id": key, "project_id": null, "line_item": null})
}

async fn costs(
    State(fake): State<Shared>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    record(&fake, "costs", &query, &headers);
    if let Some(status) = *fake.costs_status.lock().unwrap() {
        return error_reply(&fake, status);
    }
    if let Some(body) = fake.costs_body.lock().unwrap().clone() {
        return Json(body).into_response();
    }
    let grouped = query.get("group_by").map(String::as_str) == Some("api_key_id");
    if *fake.paged.lock().unwrap() && !query.contains_key("page") {
        return Json(json!({"data": [{"results": [result(None, 1.0)]}],
            "has_more": true, "next_page": "page_2"}))
        .into_response();
    }
    if *fake.paged.lock().unwrap() {
        return Json(json!({"data": [{"results": [result(None, 2.5)]}],
            "has_more": false, "next_page": null}))
        .into_response();
    }
    let data = if grouped {
        json!([
            {"results": [result(Some(OWN_KEY), 1.25), result(Some(OTHER_KEY), 10.0)]},
            {"results": [result(Some(OWN_KEY), 0.5), result(None, 100.0)]},
        ])
    } else {
        json!([
            {"results": [result(None, 11.25)]},
            {"results": [result(None, 100.5)]},
        ])
    };
    Json(json!({"data": data, "has_more": false, "next_page": null})).into_response()
}

async fn serve() -> (String, Shared, tokio::task::JoinHandle<()>) {
    let fake = Shared::default();
    let router = Router::new()
        .route("/organization/projects", get(projects))
        .route("/organization/projects/{project}/api_keys", get(keys))
        .route("/organization/costs", get(costs))
        .with_state(fake.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    (format!("http://{address}"), fake, handle)
}

fn store() -> (tempfile::TempDir, Store) {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().join("spend.sqlite")).unwrap();
    (temp, store)
}

#[tokio::test]
async fn spend_is_scoped_to_the_key_that_matches_the_model_key() {
    let (base, fake, server) = serve().await;
    let reported = api_spend::fetch(&base, ADMIN, Some(MODEL_KEY), 1_000, 2_000)
        .await
        .unwrap();
    assert_eq!(
        reported,
        Reported {
            usd: 1.75,
            scope: "key"
        }
    );
    let requests = fake.requests.lock().unwrap().clone();
    let costs = requests.iter().find(|(path, _)| path == "costs").unwrap();
    assert_eq!(costs.1["start_time"], "1000");
    assert_eq!(costs.1["end_time"], "2000");
    assert_eq!(costs.1["bucket_width"], "1d");
    assert_eq!(costs.1["group_by"], "api_key_id");
    assert!(requests.iter().any(|(path, _)| path == "keys:proj_1"));
    // Every request carried the admin key as a bearer header, and nothing else.
    let auth = fake.auth.lock().unwrap().clone();
    assert_eq!(auth.len(), requests.len());
    assert!(auth.iter().all(|value| value == &format!("Bearer {ADMIN}")));
    server.abort();
}

#[tokio::test]
async fn without_the_model_key_the_figure_is_the_organization_total() {
    let (base, fake, server) = serve().await;
    let reported = api_spend::fetch(&base, ADMIN, None, 1_000, 2_000)
        .await
        .unwrap();
    assert_eq!(
        reported,
        Reported {
            usd: 111.75,
            scope: "organization"
        }
    );
    let requests = fake.requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 1, "no key listing is needed: {requests:?}");
    assert!(!requests[0].1.contains_key("group_by"));
    server.abort();
}

#[tokio::test]
async fn a_key_that_cannot_be_identified_falls_back_to_the_organization_total() {
    let (base, fake, server) = serve().await;
    // No listed key shows this tail.
    let unknown = api_spend::fetch(&base, ADMIN, Some("sk-svcacct-zzzz-ZZZZ"), 1_000, 2_000)
        .await
        .unwrap();
    assert_eq!(unknown.scope, "organization");
    // A refused listing is a lasting fact about the Admin key's permissions.
    *fake.listing_status.lock().unwrap() = Some(StatusCode::FORBIDDEN);
    let refused = api_spend::fetch(&base, ADMIN, Some(MODEL_KEY), 1_000, 2_000)
        .await
        .unwrap();
    assert_eq!(refused.scope, "organization");
    // A failed listing is no basis for scoping: the total says what it covers.
    *fake.listing_status.lock().unwrap() = Some(StatusCode::BAD_GATEWAY);
    let failed = api_spend::fetch(&base, ADMIN, Some(MODEL_KEY), 1_000, 2_000)
        .await
        .unwrap();
    assert_eq!(failed.scope, "organization");
    // A listing that says there is more, with no way to fetch it, is truncated, not trusted.
    *fake.listing_status.lock().unwrap() = None;
    *fake.listing_body.lock().unwrap() =
        Some(json!({"data": [{"id": "proj_1"}], "has_more": true}));
    let truncated = api_spend::fetch(&base, ADMIN, Some(MODEL_KEY), 1_000, 2_000)
        .await
        .unwrap();
    assert_eq!(truncated.scope, "organization");
    server.abort();
}

#[tokio::test]
async fn costs_pages_are_followed_and_summed() {
    let (base, fake, server) = serve().await;
    *fake.paged.lock().unwrap() = true;
    let reported = api_spend::fetch(&base, ADMIN, None, 1_000, 2_000)
        .await
        .unwrap();
    assert_eq!(reported.usd, 3.5);
    let requests = fake.requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].1["page"], "page_2");
    server.abort();
}

#[tokio::test]
async fn provider_refusals_become_plain_sentences_without_the_key() {
    let (base, fake, server) = serve().await;
    for (status, expected) in [
        (StatusCode::UNAUTHORIZED, "Save a valid OPENAI_ADMIN_KEY"),
        (StatusCode::FORBIDDEN, "api.usage.read"),
        (
            StatusCode::TOO_MANY_REQUESTS,
            "BobLM will retry in 10 minutes",
        ),
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "BobLM will retry in 10 minutes",
        ),
    ] {
        *fake.costs_status.lock().unwrap() = Some(status);
        let error = api_spend::fetch(&base, ADMIN, None, 1_000, 2_000)
            .await
            .unwrap_err();
        assert!(error.contains(expected), "{status}: {error}");
        assert!(!error.contains(ADMIN), "{error}");
        // OpenAI's own words and request ID come through for every status, 401 included.
        assert!(
            error.contains(&format!(
                "OpenAI's Costs API returned HTTP {}: {MESSAGE} (request {REQUEST_ID}).",
                status.as_u16()
            )),
            "{error}"
        );
    }
    server.abort();
    let unreachable = api_spend::fetch("http://127.0.0.1:1", ADMIN, None, 1_000, 2_000)
        .await
        .unwrap_err();
    assert!(
        unreachable.contains("Could not reach OpenAI"),
        "{unreachable}"
    );
}

/// Two priced Luna calls on the API account (0.37 dollars, the price in `API_PRICES`), one
/// call on a model with no price, and the same usage on the plan, which must not count.
fn record_usage(store: &Store, at: i64) {
    store.create_session("anchor", "/fake", 1).unwrap();
    let project = store
        .reader()
        .unwrap()
        .sessions()
        .unwrap()
        .into_iter()
        .find_map(|session| session.project_id)
        .unwrap();
    for (id, account) in [("api-chat", Some(ACCOUNT)), ("plan-chat", None)] {
        store
            .create_session_in(boblm_store::NewSession {
                id,
                project_id: &project,
                name: "",
                agent: "codex",
                model: boblm_tuning::MODEL_GPT_6_LUNA,
                effort: None,
                speed: None,
                created_at: 2,
            })
            .unwrap();
        if let Some(account) = account {
            store.set_claude_account_key(id, account).unwrap();
        }
        for (model, offset) in [("gpt-6-luna", 0), ("gpt-unpriced", 1)] {
            store
                .record_event(
                    id,
                    "agent_event",
                    json!({"type":"token_usage","model":model,"input_tokens":1_000_000,
                        "cached_input_tokens":2_000_000,"cache_write_input_tokens":0,
                        "output_tokens":500_000}),
                    at + offset,
                )
                .unwrap();
        }
    }
}

fn day(year: i32, month: u32, day: u32, hour: u32) -> i64 {
    chrono::NaiveDate::from_ymd_opt(year, month, day)
        .unwrap()
        .and_hms_opt(hour, 0, 0)
        .unwrap()
        .and_utc()
        .timestamp_millis()
}

#[tokio::test]
async fn the_cached_report_sits_beside_the_estimate_and_never_crosses_cycles() {
    let (base, _fake, server) = serve().await;
    let (_temp, store) = store();
    let december = day(2026, 12, 25, 12);
    record_usage(&store, day(2026, 12, 10, 12));
    // A call before the cycle began is in neither figure.
    store
        .record_event(
            "api-chat",
            "agent_event",
            json!({"type":"token_usage","model":"gpt-6-luna","input_tokens":9_000_000,
                "cached_input_tokens":0,"cache_write_input_tokens":0,"output_tokens":0}),
            day(2026, 11, 30, 23),
        )
        .unwrap();

    // Nothing polled yet: no figure, but the estimate is there.
    let before = api_spend::view(&store, december).unwrap();
    assert_eq!(before.reported_usd, None);
    assert_eq!(before.error, None);
    assert_eq!(before.estimated_usd, 0.37);
    assert_eq!(before.unpriced_calls, 1);
    assert_eq!(before.cycle_start, day(2026, 12, 1, 0));
    assert_eq!(before.cycle_end, day(2027, 1, 1, 0));

    api_spend::refresh(
        &store,
        &base,
        Ok(ADMIN.to_owned()),
        Some(MODEL_KEY.to_owned()),
        december,
    )
    .await
    .unwrap();
    let reported = api_spend::view(&store, december).unwrap();
    assert_eq!(reported.reported_usd, Some(1.75));
    assert_eq!(reported.scope.as_deref(), Some("key"));
    assert_eq!(reported.reported_at, Some(december));
    assert_eq!(reported.error, None);

    // A failed poll keeps the figure and says why.
    api_spend::refresh(
        &store,
        &base,
        Err("Could not load the OpenAI Admin key.".to_owned()),
        None,
        december + 1,
    )
    .await
    .unwrap();
    let failed = api_spend::view(&store, december + 1).unwrap();
    assert_eq!(failed.reported_usd, Some(1.75));
    assert_eq!(failed.reported_at, Some(december));
    assert!(failed.error.unwrap().contains("Admin key"));

    // On the 1st the old figure belongs to the last cycle and is not shown as this one's.
    let january = day(2027, 1, 1, 0) + 1_000;
    let next = api_spend::view(&store, january).unwrap();
    assert_eq!(next.reported_usd, None);
    assert_eq!(next.scope, None);
    assert_eq!(next.cycle_start, day(2027, 1, 1, 0));
    assert_eq!(next.estimated_usd, 0.0);
    server.abort();
}

/// Opt-in live check against the real OpenAI Costs API with the owner's real keys. Ignored by
/// default; run with `cargo test -j4 --workspace --test api_spend -- --ignored --nocapture`.
/// It prints the scope and the figures, never a key.
#[tokio::test]
#[ignore = "calls the real OpenAI API with the owner's keys"]
async fn live_openai_costs_for_the_current_cycle() {
    let admin = boblm_server::web::openai_admin_key().await.unwrap();
    let model = boblm_server::web::openai_api_key().await.ok();
    let now = chrono::Utc::now().timestamp();
    let (start, end) = boblm_tuning::openai_api_cycle(now);
    let scoped = api_spend::fetch(
        boblm_tuning::OPENAI_COSTS_BASE_URL,
        &admin,
        model.as_deref(),
        start,
        end,
    )
    .await
    .unwrap();
    let organization = api_spend::fetch(
        boblm_tuning::OPENAI_COSTS_BASE_URL,
        &admin,
        None,
        start,
        end,
    )
    .await
    .unwrap();
    println!(
        "cycle {start}..{end}: {} ${:.4}; organization ${:.4}",
        scoped.scope, scoped.usd, organization.usd
    );
    assert_eq!(organization.scope, "organization");
    assert!(scoped.usd >= 0.0 && scoped.usd <= organization.usd + 1e-9);
}

#[tokio::test]
async fn a_malformed_reply_fails_the_poll_instead_of_under_reporting() {
    let (base, fake, server) = serve().await;
    let amount = |value: Value, currency: Value| {
        json!({"data": [{"results": [{"amount": {"value": value, "currency": currency}}]}],
            "has_more": false, "next_page": null})
    };
    for (name, body, expected) in [
        (
            "more pages without a cursor",
            json!({"data": [], "has_more": true}),
            "no next_page",
        ),
        (
            "more pages with a cursor that is not text",
            json!({"data": [], "has_more": true, "next_page": 7}),
            "no next_page",
        ),
        (
            "missing value",
            amount(Value::Null, json!("usd")),
            "no usable amount",
        ),
        (
            "text value",
            amount(json!("1.5"), json!("usd")),
            "no usable amount",
        ),
        (
            "missing currency",
            amount(json!(1.5), Value::Null),
            "no usable amount",
        ),
        ("other currency", amount(json!(1.5), json!("eur")), "eur"),
        ("no data list", json!({"has_more": false}), "no data list"),
        (
            "a day without results",
            json!({"data": [{"start_time": 1}], "has_more": false}),
            "no results list",
        ),
    ] {
        *fake.costs_body.lock().unwrap() = Some(body);
        let error = api_spend::fetch(&base, ADMIN, None, 1_000, 2_000)
            .await
            .unwrap_err();
        assert!(error.contains(expected), "{name}: {error}");
    }
    server.abort();
}

#[tokio::test]
async fn the_stored_error_keeps_openais_message_and_request_id_in_safe_form() {
    let (base, fake, server) = serve().await;
    let (_temp, store) = store();
    let now = day(2026, 12, 25, 12);
    *fake.costs_status.lock().unwrap() = Some(StatusCode::TOO_MANY_REQUESTS);
    api_spend::refresh(&store, &base, Ok(ADMIN.to_owned()), None, now)
        .await
        .unwrap();
    let stored = store
        .reader()
        .unwrap()
        .provider_spend(ACCOUNT)
        .unwrap()
        .unwrap()
        .error
        .unwrap();
    assert_eq!(
        stored,
        format!(
            "OpenAI's Costs API returned HTTP 429: {MESSAGE} (request {REQUEST_ID}). BobLM will retry in 10 minutes."
        )
    );
    assert_eq!(api_spend::view(&store, now).unwrap().error.unwrap(), stored);

    // A long message with control characters, and an unprintable, over-long request ID, are
    // cut to printable ASCII at their limits before they are stored.
    let long = format!("Line one\nline\ttwo \u{7}bell {}", "x".repeat(400));
    *fake.error_message.lock().unwrap() = Some(long);
    *fake.request_id.lock().unwrap() = Some(format!("req_{}", "y".repeat(200)));
    api_spend::refresh(&store, &base, Ok(ADMIN.to_owned()), None, now + 1)
        .await
        .unwrap();
    let stored = api_spend::view(&store, now + 1).unwrap().error.unwrap();
    assert!(
        stored.is_ascii() && !stored.chars().any(char::is_control),
        "{stored}"
    );
    let message = stored
        .strip_prefix("OpenAI's Costs API returned HTTP 429: ")
        .unwrap()
        .split(" (request ")
        .next()
        .unwrap();
    assert_eq!(message.chars().count(), 200, "{message}");
    assert!(message.starts_with("Line onelinetwo bell"), "{message}");
    let id = stored
        .split("(request ")
        .nth(1)
        .unwrap()
        .split(')')
        .next()
        .unwrap();
    assert_eq!(id.len(), 64, "{id}");

    // With no request ID header and no message, only the status and next step remain.
    *fake.error_message.lock().unwrap() = Some(String::new());
    *fake.request_id.lock().unwrap() = Some(String::new());
    api_spend::refresh(&store, &base, Ok(ADMIN.to_owned()), None, now + 2)
        .await
        .unwrap();
    assert_eq!(
        api_spend::view(&store, now + 2).unwrap().error.unwrap(),
        "OpenAI's Costs API returned HTTP 429. BobLM will retry in 10 minutes."
    );
    server.abort();
}

#[tokio::test]
async fn one_cycles_error_never_shows_as_the_next_cycles() {
    let (base, fake, server) = serve().await;
    let (_temp, store) = store();
    let december = day(2026, 12, 31, 12);
    *fake.costs_status.lock().unwrap() = Some(StatusCode::FORBIDDEN);
    api_spend::refresh(&store, &base, Ok(ADMIN.to_owned()), None, december)
        .await
        .unwrap();
    assert!(api_spend::view(&store, december).unwrap().error.is_some());
    // January has had no poll of its own yet.
    let january = day(2027, 1, 1, 0) + 1_000;
    assert_eq!(api_spend::view(&store, january).unwrap().error, None);
    // A real January failure shows.
    api_spend::refresh(&store, &base, Ok(ADMIN.to_owned()), None, january)
        .await
        .unwrap();
    assert!(
        api_spend::view(&store, january)
            .unwrap()
            .error
            .unwrap()
            .contains("HTTP 403")
    );
    server.abort();
}
