# Chat deletion

Any chat can be deleted, archived or not, and the browser asks for confirmation first. The
confirmation says that a chat which is not archived will be stopped. The session runner
serializes deletion with other commands, stops the agent and its background jobs (the same
shutdown archiving uses), and removes BobLM messages, events, tool names, schedules, credential
requests, and upload records in one transaction. Nothing is delivered after the stop: the
queued messages go with the rows, and the runner exits instead of restarting its agent. A chat
that is moving to another Claude account, or is mid-handoff to another provider, refuses deletion
until that finishes. Project files and the agent's own transcript remain outside this operation.
Deleting a root also deletes all its subagents, archived or not.

Every refusal for the whole deletion set (the chat and all its subagents) is raised before any
agent is stopped or any row is removed: once the set is reserved, the server checks that no chat
in it is mid-handoff or saving a credential, so a refused deletion changes nothing. The deleting
transaction repeats the checks.

A deletion receipt retains the chat ID so delayed creation requests cannot recreate it. It also
records whether the chat was a throwaway (ADR 0056). Deleting a chat removes its pending
subagent reports with it, so no report is left to deliver or to fail against a deleted chat.
Agent deletions also retain the deleting session ID, including on cascaded subagents.
The global session-list stream retains a deletion event so other devices remove the chat.
Upload paths remain in a cleanup queue until their files are removed; deletion retries and
server startup retry that cleanup. A credential currently being saved must finish before its
chat can be deleted.

Agents use `delete_chat(sessionIdPrefix, requestId)`. The server resolves a full ID,
or a prefix unique across all projects, so an agent may delete any chat in any
project, including chats the owner created. A prefix that matches more than one chat
is refused with a request for a longer prefix or the full ID. The target must not be
the caller and must have no unanswered owner question. Unanswered means not retired, without an answer, and
not set aside for discussion, as for idle nudges. The same question and self-deletion
guards cover every subagent in a cascade.

Agent deletion uses the shared deletion coordinator, receipt writer and upload
cleanup. It first stops and pauses child runners, then the root's transaction
rechecks the guards and removes the root and all its subagents. The
coordinator tells the paused child runners to exit after commit, or releases them
if deletion is refused. A paused child checks its deletion receipt on the normal
usage poll, so it exits after commit even if the web process crashes. Repeating
preparation is harmless, and an owner reopen releases an abandoned preparation.
Owner deletion keeps its existing command sequence and permissions, including
deletion with unanswered questions.

The server reserves the target and its subagents in the session registry, then
releases the registry lock before contacting the runners. Other chats stay
available. Commands for a reserved chat report that deletion is in progress,
and the chat list omits it. If deletion fails, the server restores the runner
entries for chats it did not confirm deleted. Deletion is refused while any chat in the set
is moving to another Claude account.

The guarded deletion and child preparation actions need the current runner code.
Older persistent runners keep supporting owner deletion. Restart those runners
when their work is safe to interrupt before using agent deletion (ADR 0040).
The migration only adds a nullable receipt column and a new table, so older
runners can keep using their existing SQL.

An agent supplies a fresh requestId UUID. Its receipt records the bound caller,
original prefix and resolved chat ID in the deletion transaction. An identical
retry returns the same receipt, even after a restart or when the prefix later
matches a different chat. Reuse by another caller or with another prefix is
refused. An identical retry can wait for an in-progress deletion without
holding the registry lock. HTTP disconnection does not cancel deletion or
upload cleanup.

Agents delete one-off peers and subagents when they are finished instead of only archiving
them (ADR 0055 caps the archive). Delete only chats whose history is no longer needed.
Deletion permanently removes BobLM's history, uploads and stored transcripts.
The provider's own transcript files remain outside this operation.

The stale-chat check (ADR 0057) deletes a subagent through the same reservation, but only if the
subagent is still stale: the server tests that after reserving it, and the deleting transaction
tests it again, so a message or reopen that arrives during the sweep keeps the chat and its
queued message.

Before deleting, the server reserves the chat and every subagent under it
(`sessions.deletion_reserved_at`, a durable mark that expires after
`DELETION_RESERVATION_TTL`, so a crash cannot block a chat forever). The refusal checks run in
the reserving transaction. While a reservation is live, a cross-provider handoff request and a
credential save on any chat in the set are refused with a sentence, so neither can start between
the checks and the delete. The reservation is released when the deletion finishes or fails.

The deleting runner remembers its hold state before it stops anything. Cancelling a prepared
deletion restores it, so a chat whose deletion was refused takes input again and a queued message
is delivered. Stale deletion uses a conditional prepare: the runner checks that it is quiet and
still stale before it stops anything, and refuses otherwise. That prepare is a new runner action,
so older persistent runners cannot handle it; restart them before relying on stale deletion
(ADR 0040).

Each runner stop in a cascade first renews the reservation and repeats the whole-set check, so a
long cascade cannot outlive the mark. If a cancelled deletion leaves input unconfirmed (the stop
made a message uncertain), the queue stays held and says why in its held reason; BobLM does not
send that message again on its own. Abandoning a prepared deletion by reopening the chat discards
the saved hold state.
