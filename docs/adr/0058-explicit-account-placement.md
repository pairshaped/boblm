# 0058: Explicit account placement

An agent can start a chat on an exact provider account with `spawn_peer`. This is for work
the owner asks to run on a named account, not regular work. Regular routing (roles, plan
allowance cutoffs, API headroom, fallback) is unchanged and is what runs when `account` is
omitted.

## The rule

An explicit account means exact placement, no fallback, no account move and no handoff. The
chat starts on that account or the spawn is refused. If the account later runs out, the chat
stops with the provider's error; BobLM never moves it.

## Argument

`spawn_peer` takes an optional `account` beside an explicit `model` and `effort`. A role spawn
rejects it, because a role chooses its own account. The value is one of:

- `claude-plan-a`, `claude-plan-b`, `claude-api-a`, `claude-api-b` for Claude models;
- `codex-plan`, `codex-api` for Codex models;
- `deepinfra` for the DeepInfra DeepSeek model and `fireworks` for the Fireworks one.

The DeepSeek providers are accounts named for the provider (`deepinfra`, `fireworks`), not
the model family. Routing receipts written before this naming stored `deepseek` as the account
of a DeepInfra step; nothing parses that string back into an account, so those receipts stay
readable and new ones store `deepinfra`.

Validation checks only that the model and effort exist in `MODELS` and that the account's
provider can run the model (`explicit_accounts` in `crates/tuning`). A mismatch is refused with
a sentence listing the accounts that can run that model.

## Gates

Regular routing policy does not apply: plan allowance cutoffs, the OpenAI API token headroom,
routing flags (`CODEX_PLAN_ROUTING_ENABLED`, `OPENAI_API_ROUTING_ENABLED`), provider
exhaustion marks and the reviewer sub-caps. The hard limits do apply:

- the provider-group open-chat caps (ADR 0043). Every model on an API account counts against
  that account's group: any Codex model on `codex-api` is in the OpenAI API group with the
  Luna reviewers, and any Claude model on `claude-api-a` or `-b` is in that account's group;
- a Claude account that is not enabled on this server, or a Codex account with no configured
  home;
- an API account whose key cannot be read (`OPENAI_SOPS_KEY`, `CLAUDE_API_SOPS_KEY_A/B`, or the
  Pi provider's key from `PI_PROVIDERS`). The key is read once at spawn, so a bad key refuses the spawn instead of leaving a
  chat that cannot start.

Pi chats store no account key: the model decides the provider, and the account only has to
match it. A Codex chat on any account other than `codex-api` launches without
`OPENAI_API_KEY` or `CODEX_API_KEY`, so a plan chat cannot authenticate as the API.

## Pinned chats

The session stores the chat's account key as it does for routed chats, and the spawn
transaction also sets `sessions.account_pinned` (migration 065). A pinned chat is skipped by
every automatic mover:

- the cross-provider handoff destination (ADR 0054) returns none;
- the Claude plan move on an exhausted weekly allowance (ADR 0047) finds no target;
- the owner's manual Claude account move refuses with a sentence saying the chat was started
  on an explicit account.

A routed chat is never pinned.

## Retry

The receipt's arguments include `account` only when it was given, so a routed spawn keeps its
old receipt shape. An identical retry returns the stored child and skips the spawn checks; a
retry that adds, drops or changes `account` conflicts. The account key is deterministic from
the arguments, so a retry cannot land elsewhere.

## Spend

Calls store the paying account (`usage_model_call.account_key`, migration 064, backfilled from
the chat's current account), so spend stays attributed after the chat is deleted. `usage_report`
rows carry `account`: `codex-plan` or `codex-api` on Codex rows, `claude-api-a`, `claude-api-b`
or `claude-plan` on Claude rows, null on Pi rows. Rows on an API account carry
`estimatedCostUsd`, computed from `API_PRICES` in the tuning crate: uncached input, cached
input, cache writes and output per million tokens.

The prices are the Standard rates published at
<https://developers.openai.com/api/docs/pricing> (requests up to 272,000 input tokens, 30-minute
cache write) and <https://platform.claude.com/docs/en/about-claude/pricing> (5-minute cache
write, Haiku 5.5 at its up-to-100,000-token prompt tier). The estimate is a floor: longer
prompts, fast speeds and 1-hour cache writes cost more. A model with no row, such as an older
Claude version, gets no estimate rather than a wrong one. Usage rows of chats deleted before
migration 064 count as the plan.
