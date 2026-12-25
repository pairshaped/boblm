//! Provider-reported OpenAI API spend for the current billing cycle (ADR 0059).
//!
//! A poller asks the organization Costs API for the cycle's spend, scopes it to BobLM's own API
//! key when that key can be identified, and caches the result in the store. The Account usage
//! screen and the `account_usage` tool read the cache next to BobLM's own estimate.
use crate::app::App;
use boblm_protocol::client::ApiSpend;
use boblm_store::{ProviderSpend, Store};
use boblm_tuning as tuning;
use serde_json::Value;
use std::sync::{Arc, Weak};

/// The account key the cached figure belongs to.
pub const ACCOUNT: &str = tuning::CODEX_ACCOUNT_KEY_API;
/// The figure covers BobLM's own API key.
const SCOPE_KEY: &str = "key";
/// The figure covers every key of the organization.
const SCOPE_ORGANIZATION: &str = "organization";

/// A figure the provider reported, and what it covers.
#[derive(Debug, PartialEq)]
pub struct Reported {
    pub usd: f64,
    pub scope: &'static str,
}

/// Ask the provider for the spend of the cycle `start..end` (Unix seconds). With the model key
/// the figure is scoped to the one listed key that matches it; without it, or when the keys
/// cannot be told apart, it is the organization total and says so.
pub async fn fetch(
    base_url: &str,
    admin_key: &str,
    model_key: Option<&str>,
    start: i64,
    end: i64,
) -> Result<Reported, String> {
    let client = reqwest::Client::builder()
        .timeout(tuning::OPENAI_COSTS_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| {
            format!(
                "Could not start the HTTP client for OpenAI costs: {error}. Check the server's TLS setup."
            )
        })?;
    // Any trouble identifying the key, from a refused listing to a truncated one, means the
    // figure is the organization total, which the screen labels as such.
    let key_id = match model_key {
        Some(model_key) => find_key(&client, base_url, admin_key, model_key)
            .await
            .unwrap_or(None),
        None => None,
    };
    let usd = total_costs(&client, base_url, admin_key, key_id.as_deref(), start, end).await?;
    Ok(Reported {
        usd,
        scope: if key_id.is_some() {
            SCOPE_KEY
        } else {
            SCOPE_ORGANIZATION
        },
    })
}

async fn get(
    client: &reqwest::Client,
    url: &str,
    query: &[(&str, String)],
    admin_key: &str,
) -> Result<Value, String> {
    // The key travels only in this header, marked sensitive so it never prints in a debug dump.
    let mut auth = reqwest::header::HeaderValue::from_str(&format!("Bearer {admin_key}"))
        .map_err(|_| {
            "The OpenAI Admin key contains characters a header cannot carry. Save the key again in the user secrets file."
                .to_owned()
        })?;
    auth.set_sensitive(true);
    let response = client
        .get(url)
        .query(query)
        .header(reqwest::header::AUTHORIZATION, auth)
        .send()
        .await
        .map_err(|error| {
            // The error names the failure, never the request headers.
            if error.is_timeout() {
                format!(
                    "OpenAI did not answer the cost request within {} seconds. BobLM will try again.",
                    tuning::OPENAI_COSTS_TIMEOUT.as_secs()
                )
            } else {
                format!(
                    "Could not reach OpenAI for the cost report. Check the server's network connection; BobLM will try again. Cause: {}.",
                    error.without_url()
                )
            }
        })?;
    let status = response.status();
    // The request ID is how OpenAI support finds the call, and it is not a secret.
    let request_id = response
        .headers()
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .map(|value| printable(value, tuning::OPENAI_COSTS_REQUEST_ID_MAX_CHARS, false));
    let body = crate::web::read_bounded(
        response,
        tuning::OPENAI_COSTS_MAX_RESPONSE_BYTES,
        "The OpenAI cost reply",
    )
    .await?;
    if !status.is_success() {
        let what = if url.ends_with("/costs") {
            "Costs API"
        } else {
            "API"
        };
        return Err(status_message(
            what,
            status.as_u16(),
            error_message(&body).as_deref(),
            request_id.as_deref().filter(|id| !id.is_empty()),
        ));
    }
    serde_json::from_slice(&body).map_err(|_| {
        "OpenAI's cost reply was not the JSON BobLM expects. BobLM will try again; if it keeps failing, the response format may have changed."
            .to_owned()
    })
}

/// `text` cut to `max` characters, keeping printable ASCII only (and spaces when `spaces`), so
/// nothing the provider sends can carry control characters or markup-breaking bytes into a
/// stored error.
fn printable(text: &str, max: usize, spaces: bool) -> String {
    text.chars()
        .filter(|c| c.is_ascii_graphic() || (spaces && *c == ' '))
        .take(max)
        .collect()
}

/// OpenAI's own `error.message`, which separates a quota error from a rate limit.
fn error_message(body: &[u8]) -> Option<String> {
    let value: Value = serde_json::from_slice(body).ok()?;
    let message = printable(
        value["error"]["message"].as_str()?,
        tuning::OPENAI_COSTS_ERROR_MAX_CHARS,
        true,
    );
    let message = message.trim();
    (!message.is_empty()).then(|| message.to_owned())
}

/// A sentence for a refused request: the status, OpenAI's message and request ID when it sent
/// them, and what to do next.
fn status_message(what: &str, code: u16, detail: Option<&str>, request_id: Option<&str>) -> String {
    let mut text = format!("OpenAI's {what} returned HTTP {code}");
    if let Some(detail) = detail {
        text.push_str(&format!(": {detail}"));
    }
    if let Some(id) = request_id {
        text.push_str(&format!(" (request {id})"));
    }
    text.push('.');
    let retry = format!(
        " BobLM will retry in {} minutes.",
        tuning::OPENAI_COSTS_RETRY_INTERVAL.as_secs() / 60
    );
    text.push_str(match code {
        401 => " Save a valid OPENAI_ADMIN_KEY in the user secrets file.",
        403 => " The Admin key needs the api.usage.read permission; create it with that permission and save it as OPENAI_ADMIN_KEY.",
        429 | 500..=599 => &retry,
        _ => " Check that the Costs API request is still supported.",
    });
    text
}

/// The cursor that follows a page, or `None` on the last page. A reply that says more pages
/// exist without a usable cursor is an error: stopping would silently under-report.
fn next_cursor(reply: &Value, field: &str, what: &str) -> Result<Option<String>, String> {
    if reply["has_more"].as_bool() != Some(true) {
        return Ok(None);
    }
    match reply[field].as_str().filter(|cursor| !cursor.is_empty()) {
        Some(cursor) => Ok(Some(cursor.to_owned())),
        None => Err(format!(
            "OpenAI's {what} said more pages exist but gave no {field} to fetch them. BobLM will try again; if it keeps failing, the response format may have changed."
        )),
    }
}

/// Sum a cycle's daily cost buckets, following pages. `key_id` keeps only that key's spend.
async fn total_costs(
    client: &reqwest::Client,
    base_url: &str,
    admin_key: &str,
    key_id: Option<&str>,
    start: i64,
    end: i64,
) -> Result<f64, String> {
    let url = format!("{base_url}/organization/costs");
    let mut total = 0.0;
    let mut page: Option<String> = None;
    for _ in 0..tuning::OPENAI_COSTS_MAX_PAGES {
        let mut query = vec![
            ("start_time", start.to_string()),
            ("end_time", end.to_string()),
            ("bucket_width", "1d".to_owned()),
            ("limit", "31".to_owned()),
        ];
        if key_id.is_some() {
            query.push(("group_by", "api_key_id".to_owned()));
        }
        if let Some(cursor) = &page {
            query.push(("page", cursor.clone()));
        }
        let reply = get(client, &url, &query, admin_key).await?;
        let buckets = reply["data"].as_array().ok_or_else(|| {
            "OpenAI's cost reply had no data list. BobLM will try again; if it keeps failing, the response format may have changed."
                .to_owned()
        })?;
        for bucket in buckets {
            let results = bucket["results"].as_array().ok_or_else(|| {
                "OpenAI's cost reply had a day with no results list. BobLM will try again; if it keeps failing, the response format may have changed."
                    .to_owned()
            })?;
            for result in results {
                if key_id.is_some_and(|wanted| result["api_key_id"].as_str() != Some(wanted)) {
                    continue;
                }
                total += amount_usd(&result["amount"])?;
            }
        }
        match next_cursor(&reply, "next_page", "cost report")? {
            Some(cursor) => page = Some(cursor),
            None => return Ok(total),
        }
    }
    Err(format!(
        "OpenAI's cost report ran past {} pages. Raise OPENAI_COSTS_MAX_PAGES in crates/tuning.",
        tuning::OPENAI_COSTS_MAX_PAGES
    ))
}

/// One result's dollars. A missing value or currency, or any currency but US dollars, is an
/// error rather than a skipped or defaulted amount, which would understate the spend.
fn amount_usd(amount: &Value) -> Result<f64, String> {
    let value = amount["value"].as_f64().filter(|value| value.is_finite());
    let currency = amount["currency"].as_str();
    match (value, currency) {
        (Some(value), Some(currency)) if currency.eq_ignore_ascii_case("usd") => Ok(value),
        (Some(_), Some(currency)) => Err(format!(
            "OpenAI reported costs in {}, and BobLM only adds up US dollars. Nothing to fix on the BobLM side; the spend stays unreported until OpenAI reports in dollars.",
            currency.chars().take(8).collect::<String>()
        )),
        _ => Err(
            "OpenAI's cost reply had a result with no usable amount or currency. BobLM will try again; if it keeps failing, the response format may have changed."
                .to_owned(),
        ),
    }
}

/// The id of the one API key, across every project, that matches `model_key`. `Ok(None)` means
/// none or several matched. The project key listing includes service-account keys, which is what
/// BobLM's own key is. Any failure or truncated listing is an error, so the caller reports the
/// organization total instead of a guess.
async fn find_key(
    client: &reqwest::Client,
    base_url: &str,
    admin_key: &str,
    model_key: &str,
) -> Result<Option<String>, String> {
    let mut matches = Vec::new();
    for project in list(
        client,
        &format!("{base_url}/organization/projects"),
        admin_key,
    )
    .await?
    {
        let Some(project_id) = project["id"].as_str() else {
            continue;
        };
        let encoded =
            percent_encoding::utf8_percent_encode(project_id, percent_encoding::NON_ALPHANUMERIC);
        let url = format!("{base_url}/organization/projects/{encoded}/api_keys");
        for key in list(client, &url, admin_key).await? {
            if let (Some(id), Some(redacted)) = (key["id"].as_str(), key["redacted_value"].as_str())
                && redacted_matches(redacted, model_key)
            {
                matches.push(id.to_owned());
            }
        }
    }
    Ok(match matches.as_slice() {
        [only] => Some(only.clone()),
        _ => None,
    })
}

/// Every object of a listing, following `after` cursors.
async fn list(client: &reqwest::Client, url: &str, admin_key: &str) -> Result<Vec<Value>, String> {
    let mut items = Vec::new();
    let mut after: Option<String> = None;
    for _ in 0..tuning::OPENAI_COSTS_MAX_PAGES {
        let mut query = vec![("limit", "100".to_owned())];
        if let Some(cursor) = &after {
            query.push(("after", cursor.clone()));
        }
        let reply = get(client, url, &query, admin_key).await?;
        items.extend(
            reply["data"]
                .as_array()
                .ok_or_else(|| {
                    "OpenAI's key listing had no data list. BobLM will use the organization total."
                        .to_owned()
                })?
                .iter()
                .cloned(),
        );
        match next_cursor(&reply, "last_id", "key listing")? {
            Some(cursor) => after = Some(cursor),
            None => return Ok(items),
        }
    }
    Err(format!(
        "OpenAI's key listing ran past {} pages. Raise OPENAI_COSTS_MAX_PAGES in crates/tuning.",
        tuning::OPENAI_COSTS_MAX_PAGES
    ))
}

/// Whether a redacted key such as `sk-svcac****XYMA` shows the same head and tail as the key.
/// The provider never lists the whole key, so this is the closest identification there is.
fn redacted_matches(redacted: &str, key: &str) -> bool {
    if !redacted.contains('*') {
        return false;
    }
    let head = redacted.split('*').next().unwrap_or_default();
    let tail = redacted.rsplit('*').next().unwrap_or_default();
    !head.is_empty()
        && tail.chars().count() >= tuning::OPENAI_COSTS_KEY_TAIL_CHARS
        && key.len() > head.len() + tail.len()
        && key.starts_with(head)
        && key.ends_with(tail)
}

/// Whether the cached report is stale enough to ask the provider again. Only a failure of this
/// cycle makes the retry interval apply; a figure or failure left over from an earlier cycle is
/// asked about again at once.
pub fn due(cached: Option<&ProviderSpend>, cycle_start_ms: i64, now_ms: i64) -> bool {
    let Some(cached) = cached else { return true };
    let current_failure =
        cached.error.is_some() && cached.error_cycle_start == Some(cycle_start_ms);
    let interval = if current_failure {
        tuning::OPENAI_COSTS_RETRY_INTERVAL
    } else {
        tuning::OPENAI_COSTS_POLL_INTERVAL
    };
    let waited = now_ms.saturating_sub(cached.checked_at);
    let interval_ms = i64::try_from(interval.as_millis()).unwrap_or(i64::MAX);
    waited >= interval_ms || (cached.cycle_start != cycle_start_ms && !current_failure)
}

/// Keeps the poller from retrying every tick when the store itself fails, which leaves the
/// cached row unchanged and so always due.
#[derive(Default)]
struct Backoff {
    until_ms: i64,
}

impl Backoff {
    fn waiting(&self, now_ms: i64) -> bool {
        now_ms < self.until_ms
    }

    fn failed(&mut self, now_ms: i64) {
        let interval =
            i64::try_from(tuning::OPENAI_COSTS_RETRY_INTERVAL.as_millis()).unwrap_or(i64::MAX);
        self.until_ms = now_ms.saturating_add(interval);
    }
}

/// Fetch the current cycle and cache the outcome. A failure keeps the earlier figure.
pub async fn refresh(
    store: &Store,
    base_url: &str,
    admin_key: Result<String, String>,
    model_key: Option<String>,
    now_ms: i64,
) -> Result<(), String> {
    let (start, end) = tuning::openai_api_cycle(now_ms.div_euclid(1000));
    let outcome = match admin_key {
        Ok(admin_key) => fetch(base_url, &admin_key, model_key.as_deref(), start, end).await,
        Err(error) => Err(error),
    };
    let store = store.clone();
    tokio::task::spawn_blocking(move || match outcome {
        Ok(reported) => {
            store.record_provider_spend(ACCOUNT, start * 1000, reported.usd, reported.scope, now_ms)
        }
        Err(error) => store.record_provider_spend_failure(ACCOUNT, start * 1000, now_ms, &error),
    })
    .await
    .map_err(|error| format!("Could not record the OpenAI spend: {error}."))?
    .map_err(|error| {
        format!("Could not record the OpenAI spend: {error}. Check the server database.")
    })
}

/// The cached report next to BobLM's estimate, for the cycle containing `now_ms`. A figure from
/// an earlier cycle is never shown as this cycle's.
pub fn view(store: &Store, now_ms: i64) -> Result<ApiSpend, String> {
    let (start, end) = tuning::openai_api_cycle(now_ms.div_euclid(1000));
    let (start_ms, end_ms) = (start * 1000, end * 1000);
    let reader = store.reader().map_err(|error| {
        format!("Could not read the API spend: {error}. Check the server database.")
    })?;
    let cached = reader.provider_spend(ACCOUNT).map_err(|error| {
        format!("Could not read the API spend: {error}. Check the server database.")
    })?;
    let (estimated_usd, unpriced_calls) =
        crate::usage_report::api_account_estimate(&reader, ACCOUNT, start_ms, end_ms)?;
    let current = cached
        .as_ref()
        .filter(|cached| cached.cycle_start == start_ms);
    Ok(ApiSpend {
        cycle_start: start_ms,
        cycle_end: end_ms,
        reported_usd: current.and_then(|cached| cached.spend_usd),
        scope: current.and_then(|cached| cached.scope.clone()),
        reported_at: current.and_then(|cached| cached.reported_at),
        estimated_usd,
        unpriced_calls,
        // Only this cycle's failure shows; an earlier cycle's is not this cycle's problem.
        error: cached
            .filter(|cached| cached.error_cycle_start == Some(start_ms))
            .and_then(|cached| cached.error),
    })
}

impl App {
    /// Poll the OpenAI costs API in the background. It ends when the app is dropped. Only the
    /// server binary starts it, so tests never reach the real provider.
    pub fn start_spend_poller(self: &Arc<Self>) {
        let app: Weak<App> = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut backoff = Backoff::default();
            loop {
                let Some(app) = app.upgrade() else { break };
                let now = crate::schedule::now_ms();
                if !backoff.waiting(now)
                    && let Err(error) = app.poll_openai_spend(now).await
                {
                    eprintln!("server: OpenAI spend: {error}");
                    backoff.failed(now);
                }
                drop(app);
                tokio::time::sleep(tuning::OPENAI_COSTS_TICK).await;
            }
        });
    }

    async fn poll_openai_spend(&self, now_ms: i64) -> Result<(), String> {
        let (start, _) = tuning::openai_api_cycle(now_ms.div_euclid(1000));
        let store = self.store.clone();
        let cached = tokio::task::spawn_blocking(move || store.reader()?.provider_spend(ACCOUNT))
            .await
            .map_err(|error| format!("Could not read the cached OpenAI spend: {error}."))?
            .map_err(|error| format!("Could not read the cached OpenAI spend: {error}."))?;
        if !due(cached.as_ref(), start * 1000, now_ms) {
            return Ok(());
        }
        // The model key only identifies BobLM's key; without it the total is the organization's.
        let model_key = crate::web::openai_api_key().await.ok();
        refresh(
            &self.store,
            tuning::OPENAI_COSTS_BASE_URL,
            crate::web::openai_admin_key().await,
            model_key,
            now_ms,
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_redacted_key_matches_only_its_own_head_and_tail() {
        let key = "sk-svcacct-AAAA-secret-middle-XYMA";
        assert!(redacted_matches("sk-svcac*****XYMA", key));
        assert!(!redacted_matches("sk-svcac*****DUsA", key));
        assert!(!redacted_matches("sk-proj*****XYMA", key));
        assert!(!redacted_matches("sk-svcacct-AAAA-secret-middle-XYMA", key));
        assert!(!redacted_matches("sk-svcac*****MA", key));
        assert!(!redacted_matches("*****XYMA", key));
    }

    #[test]
    fn polling_waits_out_the_interval_but_not_a_new_cycle() {
        let minute = 60_000;
        let cycle = 1_000_000;
        let cached = |cycle_start, checked_at, failed_cycle: Option<i64>| ProviderSpend {
            cycle_start,
            spend_usd: Some(1.0),
            scope: Some("key".into()),
            reported_at: Some(checked_at),
            checked_at,
            error: failed_cycle.map(|_| "x".to_owned()),
            error_cycle_start: failed_cycle,
        };
        assert!(due(None, cycle, 0));
        assert!(!due(Some(&cached(cycle, 0, None)), cycle, 29 * minute));
        assert!(due(Some(&cached(cycle, 0, None)), cycle, 30 * minute));
        assert!(!due(
            Some(&cached(cycle, 0, Some(cycle))),
            cycle,
            9 * minute
        ));
        assert!(due(
            Some(&cached(cycle, 0, Some(cycle))),
            cycle,
            10 * minute
        ));
        // A new cycle is asked for at once after a success, not hammered after its own failure.
        assert!(due(Some(&cached(cycle - 1, 0, None)), cycle, minute));
        assert!(!due(
            Some(&cached(cycle - 1, 0, Some(cycle))),
            cycle,
            minute
        ));
        // An earlier cycle's failure does not hold back the new cycle's first poll.
        assert!(due(
            Some(&cached(cycle - 1, 0, Some(cycle - 1))),
            cycle,
            minute
        ));
    }

    #[test]
    fn a_store_failure_backs_off_for_the_retry_interval() {
        let mut backoff = Backoff::default();
        assert!(!backoff.waiting(0));
        backoff.failed(1_000);
        assert!(backoff.waiting(1_000 + 599_999));
        assert!(!backoff.waiting(1_000 + 600_000));
    }
}
