# 0059: Provider-reported API spend

The Account usage screen (ADR 0049) and the `account_usage` tool show what the OpenAI API
account has cost this billing cycle, as the provider reports it, next to BobLM's own estimate
(ADR 0042, ADR 0058) for the same cycle. Only the OpenAI API account has a reported figure.
Claude API accounts need an organization Admin credential that BobLM does not hold, so they show
no spend and stay out of scope until one exists.

## Credential

`OPENAI_ADMIN_KEY` in the user secrets file (`OPENAI_SOPS_FILE`) is an organization Admin key
with `api.usage.read`. It is read the way the model key is (`OPENAI_ADMIN_SOPS_KEY`, one
extracted entry), cannot call models, and is never used for model calls, which keep
`OPENAI_API_KEY`. It travels only in the `Authorization` header of the in-process HTTP client,
marked sensitive; BobLM never puts it in argv, a log line, an error message or the database. Redirects
are not followed, so the header cannot leave the provider host.

## The cycle

The cycle is anchored on `OPENAI_API_CREDIT_RESET_DAY` (the 1st) and runs in UTC, because the
provider buckets costs by UTC day. `openai_api_cycle` in the tuning crate gives its start and the
next reset. The estimate counts calls whose recorded timestamp falls in the same half-open UTC
range, so the two figures cover the same span. This differs from the Toronto weeks of
`usage_report`, which is why the cycle is stated on the screen as UTC.

## Reading the provider

`GET /v1/organization/costs` with `start_time`, `end_time`, `bucket_width=1d` and `limit=31`,
following `next_page`. Each result carries `amount.value` in `usd`; any other currency is an
error rather than a wrong sum.

The figure is scoped to BobLM's own key when that key can be identified. The Costs API supports
`group_by=api_key_id` but never shows a key's value, so BobLM lists the organization's projects
and each project's API keys (`/organization/projects/{id}/api_keys`, which includes
service-account keys; BobLM's own key is one, as a live listing confirmed) and compares each
key's redacted value (`sk-svcac****XYMA`) with the model key: the same head and a tail of at
least `OPENAI_COSTS_KEY_TAIL_CHARS` characters. The match must be unique across every project
listed. Exactly one match scopes the request to that key. Anything else uses the organization
total with `scope: organization`, and the screen says so ("organization total, every key"):
no match, several matches, an unreadable model key, a refused or failed listing, a listing that
reports more pages without a cursor or runs past `OPENAI_COSTS_MAX_PAGES`. The scope is stored
with the figure.

The tail check is not proof: two keys sharing a head and tail are ambiguous, which lands on the
organization total rather than a guess. Listing project keys needs the Admin key's permission;
without it the figure is the organization total.

## Strict parsing and errors

The costs poll fails, keeping the earlier figure, when a reply is malformed rather than
guessing: no `data` list, a day with no `results`, a result with a missing or non-numeric
`amount.value` or a missing `currency`, a currency other than `usd`, or `has_more: true` with a
missing or non-string cursor (`next_page`, `last_id`).

A refused request becomes one sentence: the HTTP status, OpenAI's own `error.message` when the
reply has one, OpenAI's request ID when the `x-request-id` response header has one, and what
to do next. For example: "OpenAI's Costs API returned HTTP 429: You exceeded your current quota
... (request req_abc123). BobLM will retry in 10 minutes." The message separates a quota error
from a rate limit, and the request ID is what OpenAI support asks for. This applies to every
status, 401 included. The message is cut to `OPENAI_COSTS_ERROR_MAX_CHARS` and the request ID
to `OPENAI_COSTS_REQUEST_ID_MAX_CHARS`, both reduced to printable ASCII, and the text is stored
and shown as OpenAI wrote it. BobLM does not scrub it: it relies on OpenAI's error messages not
carrying the key, and never puts the Admin key in an error itself.

## Cache and cadence

Migration 066 adds `provider_spend`, one row per API account key: the cycle start of the figure,
its scope, when it was reported, when the provider was last asked, and the last error with the
cycle that failed (`error_cycle_start`). The server
binary starts a poller that checks once per `OPENAI_COSTS_TICK` whether a poll is due: every
`OPENAI_COSTS_POLL_INTERVAL` after a success (provider cost data lags real use by hours), every
`OPENAI_COSTS_RETRY_INTERVAL` after a failure of the current cycle, and at once when the cycle
has rolled over. If the store itself fails (reading the cache or recording the outcome), the
poller waits `OPENAI_COSTS_RETRY_INTERVAL` rather than retrying every tick. Reading the screen
or the tool never calls the provider.

The server config's `apiSpendPoller` (default true) turns the poller off. `bin/dev-instance`
writes `"apiSpendPoller": false` into the config it creates and adds it to an older dev config
on start, so a dev instance never calls the real provider. Tests never start the poller.

A failed poll records a plain-English error (ADR 0021) and keeps the earlier figure with the
cycle it belongs to. A figure or an error from an earlier cycle is never shown as the current
one; the new cycle shows "Not reported yet" until its first success, and a real failure in the
new cycle shows as its own.

## Surfaces

`accountUsage` entries carry `spend` (null except for OpenAI API): `cycleStart`, `cycleEnd`,
`reportedUsd`, `scope` (`key` or `organization`), `reportedAt`, `estimatedUsd`, `unpricedCalls`
(calls on a model without a listed price, left out of the estimate) and `error`. The modal shows
"Spend since Dec 1 (UTC)" with the reported figure and what it covers and how old it is, then
the BobLM estimate. The `account_usage` tool returns the same object per account under
`apiSpend`, with `account` naming it (`codex-api`).

The estimate is a floor (ADR 0058), so it normally sits at or below the reported figure. A large
gap means usage outside BobLM's recorded calls: other tools sharing the key, calls from chats
deleted before accounts were recorded, or prices the estimate does not model.

## Tests

Fake local HTTP endpoints cover key scoping, the organization fallback, paging, refusals and
secret hygiene, and the cached report across a failure and a cycle roll. One ignored test calls
the real API with the owner's keys and prints the scope and figures
(`cargo test -j4 --workspace --test api_spend -- --ignored --nocapture`).
