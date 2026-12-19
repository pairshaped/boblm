# 0054: Cross-provider handoff

A running chat moves from one provider's plan to another's (Claude plan to Codex plan, or
Codex plan to Claude plan) through a written handoff to a replacement chat. Same-provider moves
keep the lossless transcript copy at 100% (ADR 0047). This ADR covers only moves where the
harness changes, because a Claude transcript cannot be resumed by Codex or the reverse.

The agent writes the summary. The server does everything else: trigger, replacement, link
changes, message forwarding, archive and deletion. Agents never spawn, archive or delete their
own successors.

## Scope

A chat is eligible when it is unarchived, runs on a plan account (Claude plan or Codex plan),
and its model has a pair on the other provider. Pairs follow the rotation pairs (ADR 0023,
0043): Opus and GPT-6.3 Astra, Sonnet and Sol, Haiku and Luna. A model with no pair does not
hand off. API chats, Pi chats and archived chats never hand off. Reviewers on a plan finish where
they started; they do not hand off.

The destination is the paired model on the other provider's plan, with the source's effort
when the destination model accepts it and the model's default otherwise. The destination plan
must have more than `CLAUDE_ACCOUNT_CUTOFF_PERCENT` (2%) weekly allowance left with a reset
still ahead, the same test new chats use (ADR 0047). With no such destination, the chat stays
where it is and behaves as today.

When a same-provider destination exists (two Claude plans enabled), the chat does not hand off
across providers. It keeps running on its plan and moves by transcript copy at 100% (ADR 0047).
The summary handoff applies only when no same-provider destination has room.

## Trigger

The server's existing usage poll watches each plan account's weekly reading. When a plan has
`CLAUDE_ACCOUNT_CUTOFF_PERCENT` or less left and its reset is still ahead, the plan is
draining. The check runs inside the server; there is no separate daemon.

- A busy chat on a draining plan hands off when the plan starts draining. Busy means an
  active turn, compaction, dispatch, queued or uncertain input, or a non-empty background job
  inventory.
- An idle chat hands off on its next inbound message (owner, peer, subagent result, schedule
  or idle nudge). The server holds that message, runs the handoff turn on the old plan, then
  delivers the message to the replacement. Nothing wakes an idle chat just because its plan
  is draining.
- An archived chat is never touched. A chat reopened by a message is unarchived and follows
  the idle rule.

If the plan reaches 100% before an idle chat's next message, that chat cannot write a summary
and waits for its plan's weekly reset as before. The owner accepted this.

## Handoff state

Each chat gets at most one handoff in flight. Handoffs are idempotent: a repeated tool call,
runner restart or duplicate trigger cannot create a second replacement.

1. `requested`: the server delivers the handoff instruction. A busy chat gets it as steering
   at its next tool boundary; an idle chat gets it as the turn ahead of its held message. The
   instruction tells the agent to stop at a safe point, let running background jobs finish, start
   no new jobs or subagents, then call `hand_off` with a summary.
2. While `requested`, BobLM's spawn tools (`spawn_subagent`, `spawn_peer`) refuse that chat with
   a sentence saying it is handing off. On Claude, the existing PreToolUse hook refuses new
   background Bash commands. On Codex, the restriction is instruction-only.
3. Inbound messages that arrive while `requested` are held, not delivered to the source.
4. `hand_off(summary)` is a BobLM MCP tool available to Claude and Codex chats. It refuses
   unless the chat is `requested` and its background job inventory is empty. On success, one
   store transaction:
   - creates the replacement on the destination plan with the same project, working directory,
     name, role, difficulty and parent;
   - records `source -> replacement` in a successor table;
   - repoints stored links: children's `parent_session_id` and `root_session_id`, pending
     subagent reports and rounds, schedules, open questions, and idle nudge state;
   - moves held, queued and unacknowledged inbound messages to the replacement's queue behind
     the handoff message, in their original order;
   - marks the source `handed_off`.

   Then the server ends the source's turn and stops its child.
5. The replacement's first message is the handoff: the agent's summary, followed by
   server-written facts the agent might get wrong: the source's ID and title, open subagents
   and their IDs, and the path to the source's transcript file so the replacement can search it
   for detail the summary missed.
6. When the replacement's first turn completes (a lifecycle `completed` acknowledgment), the
   server archives the source. Seven days later (`HANDOFF_SOURCE_DELETE_AFTER`) it deletes the
   source. Deleting the source never cascades to chats whose links now point at the
   replacement.

An agent that ends its turn in `requested` without calling `hand_off` gets one reminder. If
the next turn also ends without it, the handoff is abandoned. The chat stays on its plan, held
messages are released to it in order, and the owner sees a plain error saying the handoff did
not happen and why.

## Forwarding

Other chats keep the source's ID in their context ("reply to session X"), and the server can't
rewrite that. Every delivery path that takes a session ID (`ping_peer`, `reply_to_sender`,
`message_parent`, subagent final replies, `inspect_peer`, `archive_peer`, schedules) resolves
the ID through the successor table at delivery time and follows chains (A to B to C). The table
outlives the source's deletion. Because resolution happens at delivery, the order of
simultaneous handoffs doesn't matter: a child and its parent can hand off at the same moment and
the child's result still reaches the parent's replacement.

The web UI redirects an open view of the source to its replacement.

## Caps

A handoff is exempt from the destination plan's open-chat cap, because the source is archived
once the replacement's first turn completes and the total does not grow.

## Return

A replacement is an ordinary chat on its plan. It does not return when the source plan resets.
It hands off again only when its own plan drains, by the same rules, so a chat moves at most once
per drain.

## Tunables

`HANDOFF_SOURCE_DELETE_AFTER` (7 days) and the reminder count live in
`crates/tuning/src/lib.rs`. The trigger reuses `CLAUDE_ACCOUNT_CUTOFF_PERCENT` for both providers.

## Costs

A summary loses exact tool history, prompt cache and working state. The paired model behaves
differently from the source model. The transcript path mitigates the first and does nothing for
the second. The owner accepted both for the trial month of the Codex plan.
