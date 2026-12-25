-- func: get
SELECT cycle_start, spend_usd, scope, reported_at, checked_at, error, error_cycle_start
FROM provider_spend WHERE account_key = @account_key;

-- func: succeed
INSERT INTO provider_spend(account_key, cycle_start, spend_usd, scope, reported_at, checked_at, error, error_cycle_start)
VALUES (@account_key, @cycle_start, @spend_usd, @scope, @reported_at, @reported_at, NULL, NULL)
ON CONFLICT(account_key) DO UPDATE SET
 cycle_start = excluded.cycle_start,
 spend_usd = excluded.spend_usd,
 scope = excluded.scope,
 reported_at = excluded.reported_at,
 checked_at = excluded.checked_at,
 error = NULL,
 error_cycle_start = NULL;

-- func: fail
INSERT INTO provider_spend(account_key, cycle_start, spend_usd, scope, reported_at, checked_at, error, error_cycle_start)
VALUES (@account_key, @cycle_start, NULL, NULL, NULL, @checked_at, @error, @cycle_start)
ON CONFLICT(account_key) DO UPDATE SET
 checked_at = excluded.checked_at,
 error = excluded.error,
 error_cycle_start = excluded.error_cycle_start;

-- func: api_calls
SELECT provider, model,
 CAST(SUM(input_tokens) AS INTEGER) AS input_tokens,
 CAST(SUM(cache_read_tokens) AS INTEGER) AS cache_read_tokens,
 CAST(SUM(cache_write_tokens) AS INTEGER) AS cache_write_tokens,
 CAST(SUM(output_tokens) AS INTEGER) AS output_tokens,
 COUNT(*) AS calls
FROM usage_model_call
WHERE account_key = @account_key AND created_at IS NOT NULL
 AND created_at >= @since AND created_at < @until
GROUP BY provider, model
ORDER BY provider, model;
