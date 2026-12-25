//! Cached provider-reported API spend per billing cycle (ADR 0059).
#[path = "provider_spend.generated.rs"]
mod sql;

use crate::{Reader, Result, Store};

/// The cached cost report of one API account. `spend_usd` belongs to the cycle starting at
/// `cycle_start` (Unix milliseconds); a failed poll leaves it, and its cycle, untouched.
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderSpend {
    pub cycle_start: i64,
    pub spend_usd: Option<f64>,
    /// `key` when the figure covers BobLM's own API key, `organization` for the whole organization.
    pub scope: Option<String>,
    pub reported_at: Option<i64>,
    /// When the provider was last asked, successfully or not.
    pub checked_at: i64,
    /// Why the last poll failed, if it did.
    pub error: Option<String>,
    /// The cycle (start, Unix milliseconds) that failed poll was for.
    pub error_cycle_start: Option<i64>,
}

/// One model's calls billed to an API account within a time range.
#[derive(Debug, Clone, PartialEq)]
pub struct ApiCallTotals {
    pub provider: String,
    pub model: String,
    pub input_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub output_tokens: i64,
    pub calls: i64,
}

impl Reader {
    pub fn provider_spend(&self, account_key: &str) -> Result<Option<ProviderSpend>> {
        Ok(sql::get(&self.conn, sql::GetParams { account_key })?
            .pop()
            .map(|row| ProviderSpend {
                cycle_start: row.cycle_start,
                spend_usd: row.spend_usd,
                scope: row.scope,
                reported_at: row.reported_at,
                checked_at: row.checked_at,
                error: row.error,
                error_cycle_start: row.error_cycle_start,
            }))
    }

    /// Token totals per model of calls billed to `account_key` with a timestamp in
    /// `since..until` (Unix milliseconds).
    pub fn api_call_totals(
        &self,
        account_key: &str,
        since: i64,
        until: i64,
    ) -> Result<Vec<ApiCallTotals>> {
        Ok(sql::api_calls(
            &self.conn,
            sql::ApiCallsParams {
                account_key,
                since,
                until,
            },
        )?
        .into_iter()
        .map(|row| ApiCallTotals {
            provider: row.provider,
            model: row.model,
            input_tokens: row.input_tokens.unwrap_or(0),
            cache_read_tokens: row.cache_read_tokens.unwrap_or(0),
            cache_write_tokens: row.cache_write_tokens.unwrap_or(0),
            output_tokens: row.output_tokens.unwrap_or(0),
            calls: row.calls,
        })
        .collect())
    }
}

impl Store {
    /// Record a provider-reported figure for the cycle starting at `cycle_start`, clearing any
    /// earlier failure.
    pub fn record_provider_spend(
        &self,
        account_key: &str,
        cycle_start: i64,
        spend_usd: f64,
        scope: &str,
        reported_at: i64,
    ) -> Result<()> {
        let mut conn = self.writer.lock().map_err(|_| crate::Error::Poisoned)?;
        let tx = conn.transaction()?;
        sql::succeed(
            &tx,
            sql::SucceedParams {
                account_key,
                cycle_start,
                spend_usd: Some(spend_usd),
                scope: Some(scope),
                reported_at,
            },
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Record a failed poll for the cycle starting at `cycle_start`. An earlier figure stays,
    /// with the cycle it belongs to.
    pub fn record_provider_spend_failure(
        &self,
        account_key: &str,
        cycle_start: i64,
        checked_at: i64,
        error: &str,
    ) -> Result<()> {
        let mut conn = self.writer.lock().map_err(|_| crate::Error::Poisoned)?;
        let tx = conn.transaction()?;
        sql::fail(
            &tx,
            sql::FailParams {
                account_key,
                cycle_start: Some(cycle_start),
                checked_at,
                error: Some(error),
            },
        )?;
        tx.commit()?;
        Ok(())
    }
}
