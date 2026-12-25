import { test } from "node:test";
import assert from "node:assert/strict";
import { initial, update, archivedCountLine, type Model } from "../src/app.ts";
import { limits } from "../src/generated/contract.ts";
import type { SessionInfo } from "../src/generated/contract.ts";

const chat = (id: string, archived: boolean): SessionInfo => ({
  name: id,
  sessionId: id,
  workingDirectory: "/w",
  agentSessionId: null,
  agent: "claude",
  projectId: "p",
  createdAt: 1,
  status: {
    selectionPending: false,
    queueHeld: false,
    running: false,
    turnActive: false,
    stopping: false,
    queued: 0,
    dispatching: 0,
    uncertain: 0,
    rejected: 0,
    archived,
    model: "sonnet",
    effort: null,
  },
});
const text = (node: unknown) => JSON.stringify(node);

test("the archived count shows against the limit, and only once something is archived", () => {
  const none: Model = { ...initial("t"), sessions: [chat("a", false)] };
  assert.equal(archivedCountLine(none), null);
  const some: Model = {
    ...none,
    sessions: [chat("a", false), chat("b", true), chat("c", true)],
  };
  const line = text(archivedCountLine(some));
  assert.ok(line.includes(`Archived 2 of ${limits.archivedChatLimit}`), line);
  assert.ok(!line.includes("full"));
});

test("the count line is marked full at the limit", () => {
  const sessions = Array.from({ length: limits.archivedChatLimit }, (_, i) =>
    chat(`c${i}`, true),
  );
  const line = text(archivedCountLine({ ...initial("t"), sessions }));
  assert.ok(line.includes("archive-count full"), line);
});

test("a refused archive shows the server's sentence and leaves the chat as it was", () => {
  const model: Model = {
    ...initial("t"),
    sessions: [chat("a", false)],
    active: "a",
  };
  const message =
    "There are already 100 archived chats, and at most 100 are kept; archiving this chat would pass that. Delete archived chats you no longer need, or delete this chat instead of archiving it.";
  const [next] = update(model, {
    type: "reply",
    name: "archiveSession",
    sessionId: "a",
    outcome: {
      kind: "rejected",
      error: { code: "archive_limit", message },
    },
  } as never);
  assert.equal(next.error, message);
  assert.equal(next.sessions[0]?.status.archived, false);
});
