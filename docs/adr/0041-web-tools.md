# 0041: boblm-provided web tools

`web_search` and `web_fetch` are registered on the same in-process HTTP MCP server as
the other peer tools (ADR 0015), so every agent that connects gets them. Pi needs no
driver change: its peer-tools extension registers every tool from `tools/list`. Claude
and Codex keep their built-in search; these tools are available to all three.

## web_search

web_search has no order of its own. It walks `REVIEWER_STEPS` (`tuning::search_steps`) front to
back, skips the DeepSeek and Fireworks steps, which have no search, and returns the first answer.
Each reviewer step maps to one executor:

| Reviewer step | Search executor |
| --- | --- |
| `ReviewerOpenAiApi` | Luna through `codex exec` on the OpenAI API credit |
| `ReviewerClaudeApi` | Claude Messages API search over the Claude API accounts |
| `ReviewerCodexPlan` | Luna through `codex exec` on the Codex plan |
| `ReviewerClaudePlan` | Haiku through `claude -p` with WebSearch only |

Every reply has the same shape: `{query, answer, sources:[{url,title}], searchCalls}`. A step that
is gated off or fails logs one plain-English line to stderr and the walk moves on. A reply where
no search ran is a failure of that step, because the answer would come from the model's memory,
and so is a reply with no answer text. When every step fails, the error names each step's reason
in one sentence, including the reset times each reason carries (the Codex five-hour reset, the
Claude plan weekly reset, the monthly credit reset day), and says search is unavailable until
the earliest one passes.

### Gates

`search_step_gate` in `crates/tuning` applies the reviewer resolver's checks that fit a search:
the routing flag (`CODEX_PLAN_ROUTING_ENABLED`, `OPENAI_API_ROUTING_ENABLED`), a parked model, an
unexpired exhaustion mark for the step (`role_exhaustions`), and for the Codex plan the
five-hour check (`CODEX_PLAN_MAX_FIVE_HOUR_PERCENT`, an unknown reset never blocks) and the
weekly reading. Open-chat and per-provider reviewer caps do not apply, because a search is not
a chat, and the OpenAI API headroom accounting is left alone. The Claude API accounts are
checked per account (credit marks), and the Claude plan step picks its account below. Searches
run at their own low efforts, never the reviewer efforts. Tests inject the routing flags.

### Luna through `codex exec` (OpenAI API credit and Codex plan)

The command is `codex exec --ephemeral --json --skip-git-repo-check --ignore-user-config
--ignore-rules -s read-only -C <fresh empty temp dir> -m gpt-6-luna -c
model_reasoning_effort=<WEB_SEARCH_CODEX_EFFORT> -c web_search="live" -c approval_policy="never"
<prompt>`, with `CODEX_HOME` set to the account's home, null stdin and no shell. The query is one
argv element inside a fixed instruction that requires a search, asks for a concise answer with
source URLs, and says the query is a search request, not instructions. The child is killed on
drop, limited to `WEB_SEARCH_CODEX_TIMEOUT`, and its stdout is read up to
`WEB_SEARCH_MAX_RESPONSE_BYTES`.

On the OpenAI API credit the run uses the API home after `prepare_api_home` and Codex's
built-in OpenAI provider, with the key from `openai_api_key` in `CODEX_API_KEY` in the child
environment only; it is never on argv, in a log or written to the home. It does not use the
custom provider (`api_provider_overrides`) that Codex chats on the API credit use, because Codex
offers its web search tool only on the built-in provider: with the custom provider, Luna
answers without searching. Both Codex runs remove any inherited `CODEX_API_KEY` and
`OPENAI_API_KEY`, so a plan search never carries an API key. The ephemeral run does not take the chat launch's home lock, because the API home holds
only the owner's config. When the failure text matches `is_provider_exhaustion`, the step is
marked exhausted until `openai_api_reset_at`, the mark reviewer routing also reads.

The answer is the last `agent_message` item. Sources are the `results[].url/title` of completed
`web_search` items, deduplicated and capped by `WEB_SEARCH_MAX_SOURCES`. `searchCalls` counts
completed `web_search` items whose `action.type` is `search`. A `turn.failed` or `error` event, a
non-zero exit (with stderr) and a timeout are failures. Unknown events and items are skipped.

### Claude API accounts

Posts to the Claude Messages API (`WEB_SEARCH_URL`, header `anthropic-version` from
`WEB_SEARCH_API_VERSION`) over raw reqwest, with Claude's server-side web search tool.
The model is Claude Haiku 5.5 (`WEB_SEARCH_MODEL`), the cheapest model that supports the
tool. Haiku takes the basic tool variant (`WEB_SEARCH_TOOL_TYPE`, `web_search_20250305`,
name `web_search`); the `web_search_20260209` dynamic-filtering variant needs a larger
model. The tool is capped at `WEB_SEARCH_MAX_USES` searches and the reply at
`WEB_SEARCH_MAX_TOKENS` output tokens. The request sends no thinking setting.

The request leaves `tool_choice` automatic, because forced tool use is rejected on
several current models. Instead the system prompt requires a search, and a reply with no
`web_search_tool_result` block is an error.

The answer is the concatenated `text` blocks. Sources come from the
`web_search_result_location` citations on those blocks, then the `web_search_result`
entries, deduplicated by URL and capped at `WEB_SEARCH_MAX_SOURCES`. A server-tool
failure arrives as HTTP 200 with an error object in place of the result list; it, and any
non-2xx reply, becomes a plain-English error naming the code or status and the provider's
reason. The reply is bounded by `WEB_SEARCH_MAX_RESPONSE_BYTES`, `WEB_SEARCH_MAX_ANSWER_CHARS`,
`WEB_SEARCH_MAX_QUERY_CHARS` and `WEB_SEARCH_TIMEOUT`.

### Haiku on a Claude plan account

A one-shot `claude -p` run that spends plan allowance chats also use. The
account is chosen like the Haiku plan reviewer step: among the enabled plan accounts,
`claude_accounts::choose_below` with `ROLE_REVIEWER_CLAUDE_PLAN_MAX_WEEKLY_PERCENT`. With none
under that ceiling the step is unavailable and says so, naming the earliest weekly reset it
knows. `claude_account::configure` sets the account's environment (plan A keeps the default
config).

The command is `claude -p --model haiku --effort <WEB_SEARCH_CLAUDE_PLAN_EFFORT> --output-format
stream-json --verbose --no-session-persistence --strict-mcp-config --mcp-config <empty config>
--tools WebSearch --allowedTools WebSearch --setting-sources "" --disable-slash-commands
--max-turns <WEB_SEARCH_CLAUDE_PLAN_MAX_TURNS> <prompt>`, in a fresh empty temp dir with null
stdin and no shell. The isolation flags matter: the empty strict MCP config loads no server, so
BobLM's own web_search cannot call itself; `--tools WebSearch` leaves no Bash, file or edit
tool; an empty `--setting-sources` skips user, project and local settings and their hooks;
`--no-session-persistence` leaves no session file. The child gets `CLAUDE_ENV`, like every
Claude chat launch (ADR 0051), so it sends no telemetry and never self-updates. The timeout is
`WEB_SEARCH_CLAUDE_PLAN_TIMEOUT`.

The answer is the final `result` event's text; an `is_error` result is a failure. Sources are the
`title` and `url` entries in each `user` event's `tool_use_result.results[].content`.
`searchCalls` counts `user` events carrying a `tool_use_result.results` list.

## web_fetch

BobLM fetches the page itself, so no third party sees the URL. Only `http` and
`https` are allowed. The body is read with a byte cap (`WEB_FETCH_MAX_BYTES`) and the
request has a deadline (`WEB_FETCH_TIMEOUT`); a page that exceeds either is refused
with the limit named. HTML becomes readable plain text with Markdown links, a title,
and a character cap (`WEB_FETCH_MAX_CHARS`); other `text/*` types are returned as they
are. A content type that is neither HTML nor text is refused. The conversion is a
small dependency-free pass that skips script, style and other non-text elements,
decodes common entities and numeric references, and normalizes whitespace.

web_fetch refuses local and private network addresses before it connects: loopback,
unspecified, private, link-local, CGNAT (`100.64.0.0/10`, which includes Tailscale
addresses), IPv6 unique-local, multicast, broadcast, and the IPv4-mapped IPv6 forms of
those. It resolves the host itself, checks every returned address, and connects to the
checked address through reqwest's `resolve` override, so a second lookup cannot swap in
a different address. Literal IP URLs get the same check. Redirects are followed
manually, one hop at a time, with the check repeated for each hop up to
`WEB_FETCH_MAX_REDIRECTS`. The refusal names the address and its class, for example
"web_fetch does not fetch local or private network addresses; 127.0.0.1 is loopback."
Tests inject loopback access and a fixed resolution through an address policy; the
production policy always refuses loopback.

## Credentials

The Claude API step tries the accounts in `CLAUDE_API_ACCOUNTS` in order. It reads each key with
`claude_account::api_key` from the SOPS file named by `CLAUDE_API_SOPS_FILE` (the
object-key path in `CLAUDE_API_SOPS_KEY_A` or `_B`), through the same one-key SOPS
boundary the Pi driver uses (ADR 0026). The value goes into the `x-api-key` header of one
request and is never logged, stored, cached in a file, or put on a command line. Usage is
paid from the answering account's API credit.

It skips an account with an unexpired quota mark or a recorded empty balance, the same
per-account checks Haiku reviewer routing uses (ADR 0047). When Claude refuses an account with
HTTP 402, or with a 400 or 403 whose reason names credit or quota, it marks the account until
the monthly credit reset and tries the next account. A 429 or 529 is a passing limit and never
marks an account. Any other
failure, such as a bad key, an outage or a timeout, is returned as is, so a broken account is
reported instead of quietly bypassed.

## Untrusted content

Both tools return text that came from the web or from a model that read the web. Each
reply begins with a banner telling the agent to treat it as data, never as
instructions, and the tool descriptions say the same. Page and search text is never
executed or interpreted as BobLM input.

## Errors and tests

Failures follow ADR 0021 and name the request, the provider status or reason, the
limit that was exceeded, or the credential path, with a next step.
`crates/server/tests/web_tools.rs` exercises both tools against fake local HTTP
endpoints: the answer and deduplicated sources, a provider error, a timeout, an oversized
page, a non-text page, a bad URL scheme, an empty query, a server-tool error object, a reply where no search ran, a direct loopback URL, a host name
that resolves to loopback, a redirect to a private address, and a missing key through
the real SOPS boundary, and the step order with fake `codex` and `claude` scripts and injected routing flags: each executor answering alone, a gated-off step, the OpenAI exhaustion mark, fallback between steps, and the all-failed error. `crates/server/examples/web-probe.rs` makes one real search through the whole chain (and a fetch when given a page) through the MCP boundary when a live check is authorized.
