---
# boblm-d6la
title: Wake a chat that was moved while waiting on a background job
status: completed
type: bug
priority: high
created_at: 2026-12-09T15:41:45Z
updated_at: 2026-12-09T16:38:43Z
---

A Claude chat ended its turn waiting on a background job (`bin/check`). The job finished, and the runner's account switch ran before the job's completion notice woke the chat: the switch requires an empty job inventory, and the notice lives inside the old Claude child, which the switch stops. After the move nothing woke the chat, so it sat idle and the job's result was lost (2026-12-09, implementer 8e2b5f19 moved from plan B to plan A).

## Fix

When a chat is moved between accounts (automatic switch or manual move) and its last turn ended with background jobs that had not yet woken it, queue one automated note after the move: the chat was moved to another account while waiting on background work, the completion notice was lost, so check the job's output and continue. Confirm the mechanism first (where job completion notices live and how the runner can tell a turn ended with jobs outstanding).

## Done when

- A fake-child test reproduces the lost wake: a turn ends with a job, the job finishes, the switch runs before the notice, and the note is queued.
- No note is queued when the chat had no outstanding jobs, or when the notice already started a turn.
- ADR 0047 describes it.
