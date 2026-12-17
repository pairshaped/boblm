# 0043: Role-based subagents

This supersedes ADR 0015's independent-child rule for role spawns and extends
ADR 0036's drawer. A parent asks BobLM for an implementer, reviewer or planner and never
chooses the model. BobLM resolves the role from a role table in the tuning crate
and the account readings from ADR 0037. The result names the chosen model,
effort, account, step and reason.

A visible root chat can
spawn subagents; a subagent cannot spawn another subagent. All open chats share provider caps across all roots. Native Claude Agent/Task and Codex multi-agent
use are turned off for new provider launches.

## Roles and efforts

Planners take no difficulty and run at `ROLE_PLANNER_EFFORT` (high). Two plan steps
rotate: Opus on a Claude plan, and GPT-6.3 Astra on the Codex plan (`planner-codex-plan`).
The planner takes the available step whose plan's weekly allowance resets first, by the
same comparison as implementers (below). Ties and unknown or expired readings retain table
order, which puts Opus first. The Claude step keeps the 2% cutoff and the
per-account caps (ADR 0047); the Codex step keeps the five-hour window check and the
Codex plan cap, like every Codex plan step. Missing readings and readings past reset count
as available. A planner request with neither step available is refused with one reason per
step and the earliest time a plan could take it: a weekly reset, a full Codex five-hour
window passing or a quota mark expiring. The planner chain is also what a new owner chat
suggests as its default model (ADR 0023).

planner: only when the owner explicitly asks for a planner. Agents must not spawn
one on their own initiative or because a workflow or skill says to plan. This is
agent guidance, not a server check: BobLM cannot determine who requested it.


Implementers take a difficulty of `simple` or `hard`. Default to `simple`. Use `hard` only when the task is clearly complex: concurrency, delivery
or state-machine logic, payments, auth or credentials, risky migrations, or subtle
cross-module design. Choose the available plan whose weekly allowance resets first,
regardless of provider: Sol 6.2 on the Codex plan or Sonnet on a Claude plan. Sol 6.2 runs
at high effort for either difficulty; Sonnet runs simple at medium and hard at high. Claude accounts retain their 2% cutoff and per-account caps (ADR
0047). Compare Codex with the eligible account selected by Claude's reset-first
selection. Known future resets sort before unknown or expired readings. Ties and
unknowns retain table order: Codex before Claude for implementers, and Claude A before B.
Unavailable steps fall through to the next choice. The route reason reports the
reset comparison and any availability rejection. While the
`IMPLEMENTER_PREFER_CODEX_PLAN` tunable is true, implementers skip the reset
comparison and try the Codex plan first; Claude is used only when Codex is
unavailable.

Reviewers take no difficulty. A step is skipped for any reason (spent money, headroom,
caps, disabled, not configured):

1. Luna on the OpenAI API credit while API headroom is available, xhigh.
2. Haiku on the Claude Platform API credit, xhigh, accounts A then B.
3. Luna on the Codex plan, xhigh, only while `CODEX_PLAN_ROUTING_ENABLED` is on and Luna is
   not parked.

The API credits are monthly grants that expire unused, so they go first; the plan allowances
are kept for implementers and owner chats.
4. DeepSeek V4.1 Flash on DeepInfra through Pi, high (`ROLE_REVIEWER_DEEPSEEK_EFFORT`).
5. The same model on Fireworks through Pi, high (`ROLE_REVIEWER_DEEPSEEK_FIREWORKS_EFFORT`).
6. Haiku on a Claude plan account, xhigh.

`REVIEWER_STEPS` in tuning is the only place this order lives. The resolver walks the array
front to back, and no other code depends on a step's position or on which step precedes
another. To reorder, edit that array and the `reviewer_steps_keep_the_intended_order` test;
every other routing test derives its expectations from the array.

The two plan steps (3 and 6) pick their account the way the implementer steps do: enabled
and available accounts only, earliest weekly reset first, and the per-account open-chat cap
(`MAX_OPEN_CODEX_PLAN_AGENTS`, `MAX_OPEN_CLAUDE_PLAN_AGENTS`; plan reviewers count toward
them like any other plan chat). The Codex plan step has no weekly reviewer ceiling: it uses
the Codex plan like any other Codex plan work, until the plan is exhausted. Every Codex plan
step (reviewer, implementer and planner) also skips the plan while its five-hour window is at or past
`CODEX_PLAN_MAX_FIVE_HOUR_PERCENT` (95%) and its reset is still ahead, because Codex rejects
every turn until that window resets. A five-hour reading with no reset time never blocks. The Claude plan step
keeps the CLAUDE_ACCOUNT_CUTOFF_PERCENT (2%) cutoff and also skips any Claude plan account
whose weekly use is at or above `ROLE_REVIEWER_CLAUDE_PLAN_MAX_WEEKLY_PERCENT` (80%), so
Haiku reviewers stop well before the shared cutoff and leave allowance for implementers,
planners and owner chats; among the remaining accounts the earliest reset still wins.
Implementers keep the 2% cutoff. Plan exhaustion marks work as for implementers. The refusal
reason for the Claude plan step names the 80% ceiling when it was the cause, and the reason
for the Codex plan step names the flag when it is disabled.

The DeepSeek step has no allowance window. It is skipped only when the DSF API group is
full (`MAX_OPEN_DSF_API_AGENTS`, plus the per-provider reviewer cap) or marked exhausted. A
DeepInfra quota or billing rejection marks the step until `ROLE_EXHAUSTION_RETRY` (one hour)
passes. A DeepSeek reviewer is a Pi session with no account key; it gets the same working
directory, BobLM MCP tools and appended system prompt as any Pi chat.

The Fireworks step works the same way with its own group
(`MAX_OPEN_DSF_FIREWORKS_AGENTS`), its own account kind and its own exhaustion mark. A
quota or billing rejection on a Fireworks reviewer marks only `reviewer-fireworks`, and one
on DeepInfra marks only `reviewer-deepseek`, so DeepInfra failing sends the next reviewer
to Fireworks while Fireworks failing never blocks DeepInfra. The billing phrases that
`is_provider_exhaustion` matches include Fireworks' spend-limit and suspended-account
wording; its docs do not quote the exact error text.

A reviewer spawn is refused when all six steps are unavailable, with one reason per step
(and the slot-freeing advice once when a cap caused any of them). Haiku reviewers on either
Claude account type launch with `CLAUDE_CODE_AUTO_COMPACT_WINDOW` (ADR 0051). Luna and
DeepSeek reviewers do not.

Implementers never route to Luna or DeepSeek (either provider); use `spawn_peer` with an explicit model for
that. The step ids `implementer-codex-credits` and `implementer-deepseek` still parse so
stored sessions and receipts stay readable; routing never produces them.

Every Claude plan step chooses independently among enabled accounts, draining
the one whose weekly reset comes first until it has
CLAUDE_ACCOUNT_CUTOFF_PERCENT (2%) left. Then it tries the next account. If none
has room, the role falls through to its next model step. Existing chats can
hand off at a safe idle point (ADR 0047).

The grunt role is retired. Both spawn tools refuse new grunt requests with a plain
sentence directing callers to an implementer or `spawn_peer` with an explicit
model for mechanical work. Stored sessions and receipts retain their role and
remain readable. Reviewers do independent code review; implementers own
implementation and repairs.

`CODEX_PLAN_ROUTING_ENABLED` and `OPENAI_API_ROUTING_ENABLED` are documented
tunables, both on. The first gates every Codex plan step (implementer, planner and reviewer); the second gates Luna API
reviews on the OpenAI API grant. A step whose model is in `PARKED_MODELS` is unavailable
even while its flag is on. Sol 6.2 and Astra 6.3 are offered, so the implementer and planner
plan steps are live. Parked models (Astra 6.2, Sol 6.1 and Terra) keep their labels on stored chats, but no chat can be
created with or switched to them. Parking a model means moving its entry from `MODELS` into
`PARKED_MODELS`, which turns every step that names it off; restoring it moves the entry back. The route reason names the flag when one is off, for
example "disabled by CODEX_PLAN_ROUTING_ENABLED", and says the model is parked when
that is the cause. The Codex driver stays in
place. There is no settings screen (ADR 0018).

The OpenAI API credit is reserved for Luna reviews. Implementers use the ordered
Codex plan and Claude chain above.
A reading
past its reset counts as available, and a plan account with no reading counts as
available. A step with an
active quota or billing exhaustion mark is skipped until its reset. There are no
BobLM spend budgets; provider limits remain the owner's controls. The generous
per-round runaway backstop below catches subagents that keep going unchecked.

The runner detects provider quota or billing rejections in provider error
envelopes. Pi and Codex mark their routed step after checking that the chat's
account matches. Claude marks the individual account, including for explicitly
created chats. The Haiku step tries enabled API accounts in configuration order. An
OpenAI API quota or billing mark lasts until the start of the next OPENAI_API_CREDIT_RESET_DAY (the 1st, the ChatGPT plan renewal date) UTC, or the month's
last day when it is shorter. The Claude API account has $200 of monthly credit;
quota or billing rejection marks that API account exhausted until its next monthly
credit grant day UTC, independent of billing: the 27th for A
(`ANTHROPIC_API_CREDIT_RESET_DAY_A`) and the 7th for B (`ANTHROPIC_API_CREDIT_RESET_DAY_B`).
It uses exhaustion marks, without the Claude plan cutoff. A mark with no known reset is
retried after `ROLE_EXHAUSTION_RETRY` (one hour). The resolver reads the marks in
the same request that chooses a route, so a marked step is skipped immediately.

A provider error containing "Rate limit reached" and "tokens per min (TPM)" marks
only the API reviewer step for `OPENAI_API_RATE_LIMIT_COOLDOWN` (two minutes),
including when Codex says it will retry. A short cooldown cannot replace a longer
quota or billing mark. Other rate limits leave exhaustion marks alone. Only named
billing phrases (a low credit balance, insufficient quota, payment required) count as
exhaustion, and an error that names a time window, such as per minute or TPM, never does,
because a mark can last until the monthly reset. If the
turn ends in error after a TPM rejection, the parent report says the review may
be incomplete and suggests using `ping_peer` in a few seconds to continue.
Nothing is resent automatically.

## API reviewer headroom

At spawn time, the store measures Luna calls on `codex-api` in the last
`OPENAI_API_TPM_WINDOW` (60 seconds). Only uncached tokens count: input, cache
writes and output. Cache reads are excluded, because the owner's usage showed
cached input does not trigger OpenAI rate limits; cache writes stay because they
are newly processed input.
It adds each unarchived API reviewer's last call size again when that reviewer
is mid-turn, even when the last call is older than the window. The combined
number must be strictly below `OPENAI_API_TPM_LIMIT` times
`OPENAI_API_TPM_BUDGET` (0.5). The 2,000,000-token limit is an assumption, to be
checked against the OpenAI platform limits page, which makes the spawn budget
1,000,000 uncached tokens. The unused half
leaves room for already running reviews to finish as their contexts grow.

All Luna API chats also share the global open-chat cap.
The activity-window guard also requires the number of unarchived API reviewers
to be strictly below
`OPENAI_API_MAX_ACTIVE_REVIEWERS` (4). A reviewer counts while mid-turn or when
its latest agent event or input is within the same 60-second window. A newly
spawned reviewer counts immediately, before it has a usage sample. Route
selection and receipt creation share a server lock so simultaneous spawns
cannot all claim the last slot. The lock stays held if the caller disconnects.

These defaults retain the owner's requested buffer. In a local dev-instance copy
of the usage records, the busiest minute held 3.5M total tokens, of which only
about 25,000 were uncached; the API account was never rate limited. A reviewer
reserves only the uncached part of its last call, so four mid-turn reviewers
reserve a small fraction of the 1,000,000-token budget unless their calls carry
large uncached inputs. This is a spawn guard, not a guarantee against a provider rate limit;
long reviews keep their account and may send several requests per minute.
The route reason includes the measured number that blocked an API spawn and
the chosen fallback. Haiku API fallback depends on credit exhaustion marks and the
per-account Haiku caps.

Reviews are graded blind, so parents are not told which model reviewed. For a
reviewer, the spawn result, `list_peers`, `inspect_peer`, the open-subagents list
and subagent reports omit the model, effort, provider, account and routing reason.
The full routing stays in the stored spawn receipt and the owner's web UI, and a
Haiku review is a normal review.

The role table, efforts and model IDs are constants in `crates/tuning`. The
resolver is pure: `resolve(role, difficulty, readings, exhausted_marks, api_headroom, now)`
returns a chosen route or an exhausted outcome with one plain-English reason per
step (ADR 0021). It does no I/O and takes `now` explicitly, so every boundary is
table-tested. The Claude cutoff uses fractional days to reset, so it falls
smoothly by the hour rather than stepping by whole days.

## Role spawn tools

`spawn_subagent(role, difficulty, title, message, requestId, workingDirectory, speed)`
creates a hidden subagent under the calling root. Its first message carries the
subagent reply trailer, so the child knows its final reply reaches the parent
automatically and `message_parent` is for mid-task questions only. `spawn_peer` accepts either
explicit `model` and `effort` or `role` and `difficulty`; the role form creates a
visible root chat. A reviewer is always a hidden subagent: `spawn_peer` refuses role
`reviewer` with a sentence pointing to `spawn_subagent`. Both require a title of 1 to 200 characters, stored on the
child in the spawn transaction and included in the receipt identity. Plain
`spawn_peer` creates an independent root. Both tools accept the optional
`speed` argument defined in ADR 0015. Role routing chooses the model first.
If that model can't run at the requested speed, the spawn fails.

The resolved model, effort, account, step and reason are written to the spawn
receipt. An identical retry returns that stored choice and never re-resolves, even
if readings changed. A conflicting reuse still fails. The result names the route
and lists the caller's open subagents with idle time from their last stored event.

A subagent cannot spawn another subagent. Provider caps count every unarchived
chat, including owner chats, visible peers and hidden subagents. Only agent spawns are refused or routed around a full group.
Owner creation, reopening, model changes and messages remain unrestricted.
There are no per-root or global total caps. `MAX_OPEN_REVIEWERS_PER_PROVIDER`
(3) also limits open reviewers in each provider account. Implementers and owner
chats without a reviewer role do not consume reviewer slots. Reviewer routing
skips a group when either cap is full; both are checked in the insert transaction.
For Luna API, the reviewer sub-cap and activity-window guard both allow four
reviewers, matching the total group cap. Haiku API accounts are capped at three
open chats each, so at most three Haiku reviewers fit per account.

The caps are `OPENAI_API_MAX_ACTIVE_REVIEWERS` (4) for Luna API,
`MAX_OPEN_HAIKU_API_AGENTS` (3) per Claude API account,
`MAX_OPEN_CODEX_PLAN_AGENTS` (10), `MAX_OPEN_CLAUDE_PLAN_AGENTS` (16) per Claude
plan account, `MAX_OPEN_DSF_API_AGENTS` (5) and `MAX_OPEN_DSF_FIREWORKS_AGENTS` (5).
Codex plan includes Sol 6.2 implementers, Astra 6.3 planners and Luna reviewers; every open session on it counts
toward its cap.
Claude plan includes Sonnet implementers, Opus planners and Haiku reviewers, with independent caps
for accounts A and B. Haiku API also has independent caps for accounts A and B.
DSF API counts explicit-model DeepSeek chats and routed reviewers on DeepInfra; DSF Fireworks counts those on Fireworks. Full Claude accounts are removed before
selection. Plan accounts retain reset-first ordering and the allowance cutoff;
API accounts retain configuration order and individual credit exhaustion checks.
A Claude step falls through only when every enabled account is unavailable, with
a reason naming each full account.
Current stored agent, model and account key determine the group, including plain
model-selected peers. Model or account changes move chats between groups
immediately. Other providers have no group cap.

Routing skips a full group and tries the next step, reporting the group's count,
cap and instruction to archive a finished chat. Plain model-selected peers cannot
fall through and are refused when their group is full. Role selection and receipt
creation share the role-routing lock, with another check in the insertion transaction for
both spawn tools. Accepted retries return their receipt before checking caps.
Archiving frees a slot. A subagent working folder must be inside the caller's
project after canonicalization and must exist as a directory. Both forms of
`spawn_peer` also require an existing project directory before persisting a new chat.
An identical accepted role spawn retry keeps its receipt even if its folder has since
been deleted; it never resumes the child automatically.

Role tools and configured routing steps are enabled.

## Cutover

`ROLE_SUBAGENTS_ENABLED` is true. Claude launches with its `Agent` and `Task`
tools disallowed. Codex launches with the `multi_agent` and `multi_agent_v2`
features off in the thread config and on the command line, and `ultra` is no
longer offered as a Codex effort. The appended system prompt tells agents to
start helpers with `spawn_subagent`, use role-routed `spawn_peer` for long-lived
visible implementer work (never a reviewer), expect results as messages, reuse a subagent with `ping_peer`, and
archive it with `archive_peer` when done. The native subagent history and wake
code stays for chats started before the cutover.

## Parent and lifetime

A chat may record a provider `account_key`. The tuning table
`CODEX_ACCOUNT_HOMES` maps `codex-plan` and `codex-api` to their CODEX_HOME
directories; a null key keeps the inherited environment. The AgentFactory sets
that home on the Codex child and reads the account ID from it. Role spawns set the
key from the chosen route: the Codex plan steps use `codex-plan`, and the OpenAI
API step uses `codex-api`. That home's provider reads the OpenAI key from the
child environment, injected from SOPS per spawn (ADR 0023).

`CLAUDE_ACCOUNT_KEY_PLAN_A/B` name the subscription accounts and
`CLAUDE_ACCOUNT_KEY_API_A/B` name the API accounts. `CLAUDE_ACCOUNT_HOMES` maps
them to their config homes. The factory injects `ANTHROPIC_API_KEY` from the
selected account's SOPS key, `ANTHROPIC_API_KEY_A` or `ANTHROPIC_API_KEY_B`
(ADR 0025). It removes inherited OAuth, auth-token and provider-override variables
from API children. Plan children never inherit an API key or auth-token
override. API homes have no subscription login and use their own account key
as their usage identity. Missing credentials fail the spawn. See ADR 0047 for
per-account usage, independent selection and idle transcript handoff.

A subagent session records `parent_session_id`, `root_session_id` and `role` in
the same spawn transaction as the child and its first input. A plain root has all
three null; a role-routed root from `spawn_peer` has its role but no parent or root
link. The fields travel in the session list snapshot and the existing created
payload; no new list event kind is added. The browser hides sessions with a parent
or root link from the sidebar on every device. `list_peers` and `inspect_peer`
expose the link and role so an agent can tell a subagent from a root.

The parent archives its own subagents and may reopen them. Archiving a root
cascades to its subagents, and deleting a root deletes its subagents with the same
deletion receipts and upload cleanup as ADR 0030. The idle
backstop archives after 8 hours; the hourly prune deletes subagents 3 days after archive.
The drawer is a read-only live view with Stop and Archive. Subagent questions,
failures and stalls surface on the root's sidebar entry.

## Superseded reports

A subagent can finish more than one turn before it is quiet, for example when queued
follow-up work starts right after a result. Each result queues its own `subagent_reports`
row, but the parent needs one message: the report is built from the child's latest
assistant text, so two rows would send identical text.

When the scheduler finds several pending rows for one child, it delivers the row for the
newest result and marks the older pending rows `superseded`. A superseded row sends nothing
and is never retried. The rule is applied as soon as the newer row exists, without waiting
for the child to go quiet, because the newest row always carries the final text. A result that
arrives after the child was quiet and a report was delivered is a new report, as before. A
failed newest report is recorded as failed and does not revive the superseded rows.

## Error reports

A subagent's `driver_error`, `model_error` or `delivery_timeout` event queues a
report in the same transaction that stores the event. Error reports are delivered
without consulting the child's status. A child whose process never starts keeps
its input held, so waiting for it to go quiet would hide the failure forever.

The parent message names the subagent, quotes the stored error sentence, and says
to fix the cause and use `ping_peer`, or use `archive_peer` and start another
subagent. It includes the same open-subagent list and parent reply trailer as a
result report. A timeout from a live runner that records no message uses a plain
sentence explaining the missing consumption acknowledgment and held input.

Identical error sentences from one child queue one report until a later
`command_lifecycle` `started` acknowledgment, Codex `system` `turn_started` event,
or result. Resume alone does not reset this deduplication. A different error sentence queues a new report. Error reports
are excluded from result coalescing, so a delivered result cannot suppress a later
error, and newer pending results cannot supersede errors. A bare result after an
error adds no report unless the child wrote new assistant text.

Quota, billing and rate-limit failures emitted as assistant text followed by a
result keep their existing result report. Those events do not queue an error
report. Report delivery uses a UUID derived from the child and source event, so a
web restart cannot accept the same report twice at the parent.

## Runaway subagents

Only subagents have a runaway limit. Root chats, including role-routed visible
roots, are never limited. `SUBAGENT_ROUND_MAX_TOKENS` is 400,000,000 input,
cache-read, cache-write and output tokens combined; `SUBAGENT_ROUND_MAX_CALLS`
is 3,000 model calls. Both tunables are deliberately generous: measured lifetime
maxima were 51.5 million input
and 122,000 output tokens over 215 calls for implementers, and 111 million input
and 1.19 million output tokens over 809 calls for reviewers. A long review can
span several rounds. These ceilings catch runaway work rather than budget normal
runs.

A round starts at the latest `message_appended` event whose authenticated sender
is the subagent's parent, including the spawn message. A fresh parent ping starts
a new round immediately. Retrying an accepted message UUID adds no event and
does not reset the round. Owner messages, other peers, results and resume actions
do not start rounds. Usage comes from `usage_model_call` rows after that event
sequence, which orders events even when timestamps match. Repeated Claude
content blocks update the same call rather than count as new calls.

After recording and applying a batch containing model usage, the runner checks
the round. Equality is allowed; crossing either ceiling records one row in
`subagent_round_pauses`, a `driver_error` event and its error report atomically.
The row stores the round sequence, both totals and both limits; the event records
the plain-English reason using the existing error contract. The report's source
kind is `subagent_runaway_limit`. That durable round marker prevents duplicate
interrupts and reports, including after a restart. The serialized actor then uses
its ordinary interrupt path, holding unconfirmed input without discarding or
replaying it. A crash after the marker stops the provider through runner
supervision and recovers with input held.

The runner owns this check so a parent ping cannot change rounds between checking
usage and interrupting the turn. It also works while the web server is down. Live
runners keep their loaded code and acquire the check on their next safe restart;
the round-marker table is an add-only migration and the runner protocol stays
compatible (ADR 0040).

The outbox delivers the pause reason immediately, with the totals, crossed limit,
open-subagent list and report reply trailer. It asks the parent to inspect the
subagent with `inspect_peer` and judge whether it is still making real progress.
After a runaway pause, the parent decides whether to ping for a fresh round or
archive; if unsure, it asks the owner with `ask` before continuing.
Nothing continues automatically.

## Migration compatibility

The parent-link and role-exhaustion migrations are add-only: nullable columns,
an index, and one new table, with no table rebuild or CHECK change. A test runs
the previous release's sessions SQL after migrating. Older live runners keep
their loaded code and continue reading the session rows they already understand
(ADR 0040).

The report-state migration rebuilds the small `subagent_reports` table to allow the
`superseded` state and recreates the queue trigger unchanged in the same transaction. Rows
and columns are kept, and a runner that has not restarted still queues `pending` rows
through the trigger.

The error-report migration adds two columns and a new event trigger. Existing
result inserts default to `source_kind = 'result'`; the result trigger and existing
columns remain compatible with loaded runners. Error text is stored separately
from a failure to deliver the report, so delivery bookkeeping cannot erase it.

## Root idle nudges

A consumed report can trigger one idle-nudge opportunity for its root parent
(ADR 0046). Its authenticated child sender and derived report message UUID identify
it. Direct peer messages do not qualify. Open children and pending report rows
participate in the quiet check; subagents never receive idle nudges themselves.
