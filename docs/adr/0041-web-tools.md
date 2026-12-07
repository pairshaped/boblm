# 0041: boblm-provided web tools

`web_search` and `web_fetch` are registered on the same in-process HTTP MCP server as
the other peer tools (ADR 0015), so every agent that connects gets them. Pi needs no
driver change: its peer-tools extension registers every tool from `tools/list`. Claude
and Codex keep their built-in search; these tools are available to all three.

## web_search

Posts to the Claude Messages API (`WEB_SEARCH_URL`, header `anthropic-version` from
`WEB_SEARCH_API_VERSION`) over raw reqwest, with Claude's server-side web search tool.
The model is Claude Haiku 5.5 (`WEB_SEARCH_MODEL`), the cheapest model that supports the
tool. Haiku takes the basic tool variant (`WEB_SEARCH_TOOL_TYPE`, `web_search_20250305`,
name `web_search`); the `web_search_20260209` dynamic-filtering variant needs a larger
model. The tool is capped at `WEB_SEARCH_MAX_USES` searches and the reply at
`WEB_SEARCH_MAX_TOKENS` output tokens.

The request leaves `tool_choice` automatic, because forced tool use is rejected on
several current models. Instead the system prompt requires a search, and a reply with no
`web_search_tool_result` block is an error, so an answer from the model's memory never
reaches the caller. A reply with no answer text is also an error.

The answer is the concatenated `text` blocks. Sources come from the
`web_search_result_location` citations on those blocks, then the `web_search_result`
entries, deduplicated by URL and capped at `WEB_SEARCH_MAX_SOURCES`. A server-tool
failure arrives as HTTP 200 with an error object in place of the result list; it, and any
non-2xx reply, becomes a plain-English error naming the code or status and the provider's
reason. The reply is bounded by `WEB_SEARCH_MAX_RESPONSE_BYTES`, `WEB_SEARCH_MAX_ANSWER_CHARS`,
`WEB_SEARCH_MAX_QUERY_CHARS` and `WEB_SEARCH_TIMEOUT`. Kagi is a later fallback.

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

web_search tries the accounts in `CLAUDE_API_ACCOUNTS` in order. It reads each key with
`claude_account::api_key` from the SOPS file named by `CLAUDE_API_SOPS_FILE` (the
object-key path in `CLAUDE_API_SOPS_KEY_A` or `_B`), through the same one-key SOPS
boundary the Pi driver uses (ADR 0026). The value goes into the `x-api-key` header of one
request and is never logged, stored, cached in a file, or put on a command line. Usage is
paid from the answering account's API credit.

It skips an account with an unexpired quota mark or a recorded empty balance, the same
per-account checks Haiku reviewer routing uses (ADR 0047). When Claude refuses an account with
HTTP 402, or with a 400 or 403 whose reason names credit or quota, web_search marks it until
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
the real SOPS boundary. `crates/server/examples/web-probe.rs` makes one real search (and a fetch when given a page) through the MCP boundary when a live check is authorized.
