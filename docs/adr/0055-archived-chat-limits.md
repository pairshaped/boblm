# 0055: Archived chat limits

The owner keeps few archived chats. Agents had archived thousands of one-off chats, which
filled the sidebar and grew the `listSessions` reply past the browser's 1 MiB limit. Two limits
in `crates/tuning` now cap the archive.

- `ARCHIVED_CHAT_LIMIT` (100): archived chats across every project, subagents included. Throwaway chats (ADR 0056) are never archived, so they never count.
- `ARCHIVED_SUBAGENT_LIMIT_PER_CHAT` (5): archived subagents one root chat may keep. Archiving
  a root never counts against its own limit.

## Enforcement

The store enforces both inside the archive transaction (`Store::set_archived`), so every path
through the runner is covered and a refusal changes nothing. Archiving a root counts its whole
cascade: the root and each of its unarchived subagents add to the global count, and the
subagents add to the root's per-chat count. A cascade that would pass either limit is refused
as a whole. Archiving a chat that is already archived is never refused, and reopening and
deleting are never limited.

A refusal is `archive_limit` (HTTP 409) with a plain sentence that names the count, the limit
and the next step: delete archived chats or subagents that are no longer needed, or delete the
chat instead of archiving it (ADR 0021). A refusal does not stop the chat's runner, and it crosses the runner transport as its own
kind (`archive_limit`) so a persistent runner reports it the same way.

## Paths that archive

- The web Archive action and the `archive_peer` tool go through `archive_cascade` and show or
  return the refusal.
- The idle-subagent sweep (ADR 0043) leaves the subagent active when the archive is refused and
  logs the refusal at most once per prune interval. The prune sweep deletes archived subagents
  by age, which frees the room.
- A Claude account move archives an idle chat briefly to stop it (ADR 0047). At the limit the
  move fails with the refusal in its message and the chat stays on its account.
- A cross-provider handoff archives its source (ADR 0054) outside the limits, because the
  server deletes that source once the handoff settles. Handed-off sources are not counted
  toward either limit, so a full archive never blocks a handoff and a source never blocks a
  later archive.

## Display

The sidebar shows `Archived N of 100` once any chat is archived and marks it when the archive
is full. The limit reaches the browser as `limits.archivedChatLimit` in the generated contract.

A refusal for the per-root limit names that limit, like the total one does.
