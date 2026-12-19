---
# boblm-202n
title: Cross-provider handoff at 2% plan allowance
status: todo
type: feature
created_at: 2026-12-19T16:02:46Z
updated_at: 2026-12-19T16:02:46Z
parent: boblm-fava
---

Implement ADR 0054 (docs/adr/0054-cross-provider-handoff.md): a running chat on a draining plan hands off to a replacement on the other provider's plan through an agent-written summary. The server owns the trigger, replacement, link changes, forwarding, archive and deletion.

## Acceptance

- [ ] Draining detection in the server's usage poll for Claude plan and Codex plan (<= CLAUDE_ACCOUNT_CUTOFF_PERCENT left, reset ahead); destination must clear the cutoff; same-provider destination with room suppresses the cross-provider handoff.
- [ ] Scope: unarchived plan chats with a paired model only; API, Pi, archived chats and plan reviewers excluded.
- [ ] Busy chats get the handoff instruction as steering when the plan starts draining; idle chats get it as the turn ahead of their next inbound message, which is held. Nothing wakes idle or archived chats.
- [ ] `requested` state: spawn_subagent and spawn_peer refuse the chat; the Claude PreToolUse hook refuses new background Bash; inbound messages are held.
- [ ] `hand_off(summary)` MCP tool for Claude and Codex chats, refused unless `requested` with an empty job inventory. One store transaction creates the replacement (paired model, same project, cwd, name, role, difficulty, parent), records the successor, repoints stored links (children, subagent reports and rounds, schedules, questions, idle nudge state), moves held/queued/unacknowledged messages in order behind the handoff message, marks the source `handed_off`. Idempotent under retries and runner restarts.
- [ ] Replacement's first message: summary plus server-written source ID/title, open subagents, source transcript path.
- [ ] Source archived on the replacement's first lifecycle `completed`; deleted after HANDOFF_SOURCE_DELETE_AFTER (7 days) without cascading to repointed chats.
- [ ] One reminder if a turn ends in `requested` without `hand_off`; then abandon, release held messages to the source in order, show the owner a plain-English error (ADR 0021).
- [ ] Forwarding: every session-ID delivery path resolves through the successor table at delivery time, following chains; the table survives deletion. Simultaneous parent/child handoffs deliver correctly.
- [ ] Handoffs exempt from the destination open-chat cap.
- [ ] Web UI redirects an open view of the source to its replacement.
- [ ] New tunables alphabetized in crates/tuning/src/lib.rs; protocol regenerated if contract values change.

## Tests

Fake children only (no real Claude or Codex). Cover at least: busy trigger; idle lazy trigger with the held message delivered to the replacement after the handoff; archived chat untouched; duplicate hand_off call; runner restart mid-handoff; message arriving mid-handoff; unacknowledged message moved; parent and child handing off concurrently; forwarding chain A->B->C; abandon path; deletion after 7 days not cascading; cap exemption; no destination with room.

## Constraints

- New migration: run `bin/backup-db --label pre-NNN` before applying it to the live database (ADR 0053).
- Marmot migrations and generated bindings; SQL beside its Rust owner.
- cargo commands use -j4 and --workspace; run cargo fmt and bin/check before reporting.
- Verify against bin/dev-instance (ADR 0014).
