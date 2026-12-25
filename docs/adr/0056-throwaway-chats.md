# 0056: Throwaway chats

Agents create chats for one-off work (test runners, probes, evaluation scenarios, scripted
fan-out) and then archive them. A throwaway chat is deleted instead, so nothing piles up in the
archive (ADR 0055) and nobody has to remember the second step.

## The flag

`sessions.throwaway` is a durable boolean, default off. It is set when the chat is created:

- `createSession` over HTTP and the `spawn_peer` tool take an optional `throwaway`, default false.
- `spawn_subagent` takes the same field and defaults it to true. A caller passes false for a
  subagent whose transcript is worth keeping.
- A cross-provider replacement inherits the flag from its source (ADR 0054).

`SessionInfo.throwaway` carries it to the browser, which marks the chat in the list.

## Archive becomes delete

Every archive request goes through `archive_cascade`: the web Archive action, the HTTP
`archiveSession` command and the `archive_peer` tool. For a throwaway chat it runs the normal
delete (ADR 0030), which stops the agent and its jobs first, and reports that the chat was deleted.
The HTTP reply carries the chat's last status marked archived; the list stream's deletion event
removes the chat from every browser. `archive_peer` replies with `deleted: true`.

Archiving a root first goes through the archive limits (ADR 0055) and archives the root and its
other subagents. Only then does it delete the root's throwaway subagents, so a refused archive
deletes nothing. The store never archives a throwaway subagent: a root's archive skips them
(including one spawned while the archive ran), and archiving one directly is refused with a
sentence unless it is a handoff source. They are deleted right after, and a retry of the archive finishes any that remain. Deleting a root deletes all its subagents, as for any chat. A throwaway chat is never
archived, so it never counts toward either archive limit.

A throwaway handoff source keeps the ordinary handoff lifecycle: the server archives it and
deletes it a week later, because the replacement's first message refers to it. Handoff already
repoints the source's subagents to the replacement, so deleting the source takes no subagents
with it, and deleting the replacement root deletes them.

## What does not apply

There is no idle sweep. A throwaway subagent stays while its root is active, so a parent can
reuse it with `ping_peer` between rounds; the idle-subagent backstop (ADR 0043) skips it.
Pinging a subagent that has been deleted fails with a message to spawn a new one.

## Display

The sidebar status line says `throwaway` under such a chat, with a tooltip that it is deleted
instead of archived.

A retry of an archive request on a throwaway that is already deleted answers as the first request
did: the deletion receipt records the flag. If the chat's last status cannot be read before the
deletion, the reply carries a placeholder status marked archived rather than an error.

The delete after a root's archive can be missed (a crash, or a refusal such as a credential being
saved). The scheduler tick repairs this: it deletes every throwaway subagent whose root is archived
or deleted, through the ordinary delete path with its normal refusals, and retries on the next tick.
Failures are logged at most once per prune interval.

The archive-retry lookup resolves a deleted throwaway by its full ID or a unique prefix within the
caller's project, using the project recorded on the deletion receipt. An ambiguous or empty prefix stays an
error. A receipt written before it recorded a project is found by its full ID alone.
