---
# boblm-yb3b
title: Switch running Claude chats only when the account runs out
status: completed
type: feature
priority: high
created_at: 2026-12-09T14:05:42Z
updated_at: 2026-12-09T16:38:43Z
---

Running Claude chats, roots and subagents alike, switch plan accounts only when the current account has actually run out: a provider weekly usage-limit failure or a weekly reading of 100%. They don't switch at the 2% cutoff. The 5-hour window never triggers a switch.

The move stays the existing transcript copy plus the continuation note for a turn cut off by the limit. The owner chose using the last 2% over cleaner handoffs; context size doesn't change the move.

`CLAUDE_ACCOUNT_CUTOFF_PERCENT` still governs routing for new chats and role spawns.

Out of scope: a `handoff` tool that writes a fresh successor chat, forwarding from old session IDs, and an owner "switch all idle chats" action. Those can come back as their own Bean if wanted.

## Done when

- ADR 0047 describes the design.
- Tests: 98-99% weekly doesn't switch; a weekly usage-limit failure switches and queues the continuation; a 100% reading switches an idle chat; a 5-hour limit doesn't switch; new-chat routing still respects the cutoff.
- `bin/check` passes and the change is tested against `bin/dev-instance`.
