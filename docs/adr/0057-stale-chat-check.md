# 0057: Stale-chat check

Chats pile up. Subagents that finished their work linger, and the owner's own chats go quiet
without anyone deciding they are done. A daily check deletes stale subagents and asks the owner
about stale top-level chats. It never deletes a top-level chat on its own.

## Schedule

The scheduler tick runs the check when `STALE_CHAT_CHECK_INTERVAL` (24 hours) has passed since
the durable last-run time in `stale_chat_check`, or when it has never run, which is the first
tick after a deploy. There is no clock time or time zone. `Store::claim_stale_check` tests the
interval and records the run in one transaction, before any work starts, so a second tick or a
restart cannot run the check twice. A chat the run could not handle waits for the next run.

## What counts as stale

A chat's last activity is `sessions.activity_at`, or its creation time when that is later. A
trigger on `events` keeps it up to date, so it is a constant-time read that never scans the
events table, and it stays correct when a runner process that predates a release writes the
event. Only real activity counts:

- `message_appended`: an owner or peer message.
- `agent_event` of type `assistant`, `user`, `result` or `command_lifecycle`: an agent turn and
  the lifecycle acknowledgements of its messages.
- `questions_changed`: a question asked, answered or set aside.
- `archive_changed`: archiving and reopening. An archived chat is stale a set time after it was
  archived.

Everything else is noise and never counts: `state_summary` (appended to every chat on an account
at each usage refresh and on every status change, archived chats included), `delivery_changed`,
stream deltas, `usage`, `background_jobs`, `system`, and runner stop and start events.

A handoff source (ADR 0054) is never a candidate: its own lifecycle deletes it.

A chat with an unanswered owner question is skipped. An unarchived chat must also be quiet:
no turn running, nothing queued, dispatching or uncertain, and no running job. A chat with a
pending subagent report is not exempt.

## Acting is atomic

The check reads its candidates in one query and then acts on each one separately, so every action
tests the chat again where it takes effect, with the same rules:

- A subagent is deleted through the delete reservation (ADR 0030). After the chat is reserved,
  which stops new work reaching it, the server tests staleness; the deleting transaction tests
  it once more. A message, reopen, question or turn that arrived after the snapshot leaves the
  chat in place with its queue intact.
- A top-level chat is flagged by one statement that requires it to be unkept, unflagged, quiet
  and still past the cutoff, so a Keep or a message that raced the check is never overwritten.

## Subagents are deleted

A subagent whose last activity is at least `STALE_SUBAGENT_AGE` (48 hours) old, archived or
idle, is deleted through the ordinary delete path (ADR 0030), which stops its agent and jobs
first. There is no confirmation and no Keep. A parent that reuses a subagent with `ping_peer`
inside the window refreshes its last activity, so it survives. The system prompt tells agents
about the 48 hours.

## Top-level chats are flagged

A top-level chat that is not kept and whose last activity is at least `STALE_CHAT_AGE` (7 days)
old gets `sessions.review_flagged`. The owner sees a "review" mark in the sidebar, a
"N to review" count under the project list, and Keep and Delete in the chat header. Delete
asks for the usual confirmation (ADR 0030).

Keep (`keepChat` with `kept: true`) is permanent. It sets `sessions.kept`, clears the flag, and
exempts the chat from every later check until the owner presses Unkeep (`kept: false`), after
which the check may flag it again. Keep and Unkeep apply to top-level chats only; a subagent is
refused with a sentence. Kept chats still count toward `ARCHIVED_CHAT_LIMIT` (ADR 0055).

New activity in a chat, or reopening it, clears its flag in the transaction that records the
event. Agents cannot keep a chat or clear a flag: there is no MCP tool for it.

Each change to a chat's flag or Keep is a `review_changed` event on the session-list stream,
so every browser updates without reloading the list.

## Deleting safely

The server reserves the subagent (ADR 0030), then asks its runner for a conditional prepare. The
runner refuses, stopping nothing, unless it has no queued, dispatching or uncertain message, no
running turn, tool or job, and the store still reports the chat stale at the cutoff. A refusal
leaves the chat untouched. Once prepared, the deleting transaction tests staleness a last time as
a backstop. Every refusal or error cancels the prepared deletion for the chat, which restores the
runner's hold state.
