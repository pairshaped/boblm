import { test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { mountProgram } from "@pairshaped/hypertea/testing";
import {
  initial,
  program,
  reviewCountLine,
  update,
  type Model,
} from "../src/app.ts";
import {
  parseSessionInfo,
  type SessionInfo,
} from "../src/generated/contract.ts";

const chat = (id: string, extra: Partial<SessionInfo> = {}): SessionInfo => ({
  name: `Chat ${id}`,
  sessionId: id,
  workingDirectory: "/w",
  agentSessionId: null,
  agent: "claude",
  projectId: "p",
  createdAt: 1,
  status: {
    selectionPending: false,
    queueHeld: false,
    running: true,
    turnActive: false,
    stopping: false,
    queued: 0,
    dispatching: 0,
    uncertain: 0,
    rejected: 0,
    archived: false,
    model: "sonnet",
    effort: null,
  },
  ...extra,
});
const base = (sessions: SessionInfo[], active: string): Model => ({
  ...initial("t"),
  projects: [{ projectId: "p", name: "p", path: "/p", createdAt: 1 }],
  sessions,
  active,
});
const reviewEvent = (
  id: string,
  seq: number,
  reviewFlagged: boolean,
  kept: boolean,
) =>
  ({
    type: "listEvent",
    event: {
      kind: "review_changed",
      sessionId: id,
      seq,
      createdAt: 1,
      payload: { reviewFlagged, kept },
    },
  }) as const;

test("the contract carries the review flag and Keep, both defaulting off", () => {
  const flagged = parseSessionInfo(
    chat("a", { reviewFlagged: true, kept: false }),
  );
  assert.equal(flagged.reviewFlagged, true);
  assert.equal(parseSessionInfo(chat("b")).kept, undefined);
});

test("a review_changed event flags, keeps and clears a chat in the model", () => {
  let model = base([chat("a")], "a");
  [model] = update(model, reviewEvent("a", 1, true, false));
  assert.equal(model.sessions[0]?.reviewFlagged, true);
  [model] = update(model, reviewEvent("a", 2, false, true));
  assert.equal(model.sessions[0]?.reviewFlagged, undefined);
  assert.equal(model.sessions[0]?.kept, true);
  [model] = update(model, reviewEvent("a", 3, false, false));
  assert.equal(model.sessions[0]?.kept, undefined);
});

test("the sidebar counts only the top-level chats flagged for review", () => {
  assert.equal(reviewCountLine(base([chat("a")], "a")), null);
  const model = base(
    [
      chat("a", { reviewFlagged: true }),
      chat("b", { reviewFlagged: true }),
      chat("c", { kept: true }),
      chat("kid", {
        reviewFlagged: true,
        parentSessionId: "a",
        rootSessionId: "a",
      }),
    ],
    "a",
  );
  const line = JSON.stringify(reviewCountLine(model));
  assert.ok(line.includes("2 to review"), line);
});

test("Keep sends keepChat for the chat, and a refusal shows the server's sentence", () => {
  const model = base([chat("a", { reviewFlagged: true })], "a");
  const [, effects] = update(model, {
    type: "keepChat",
    sessionId: "a",
    kept: true,
  });
  assert.deepEqual(
    effects.find((e) => e.type === "request"),
    {
      type: "request",
      name: "keepChat",
      body: { sessionId: "a", kept: true },
      sessionId: "a",
    },
  );
  const [failed] = update(model, {
    type: "reply",
    name: "keepChat",
    sessionId: "a",
    outcome: { kind: "rejected", error: { code: "invalid", message: "Nope." } },
  } as never);
  assert.equal(failed.error, "Nope.");
});

test("the sidebar badges a flagged chat but not a kept one, and the header offers Keep or Unkeep and Delete", async () => {
  const model = base(
    [
      chat("flag", { reviewFlagged: true }),
      chat("kept", { kept: true }),
      chat("plain"),
    ],
    "flag",
  );
  const dom = new JSDOM('<div id="app"></div>', {
    pretendToBeVisual: true,
    url: "http://localhost",
  });
  Object.assign(globalThis, {
    window: dom.window,
    document: dom.window.document,
    Node: dom.window.Node,
    Element: dom.window.Element,
    HTMLElement: dom.window.HTMLElement,
    HTMLInputElement: dom.window.HTMLInputElement,
    HTMLTextAreaElement: dom.window.HTMLTextAreaElement,
    HTMLSelectElement: dom.window.HTMLSelectElement,
    requestAnimationFrame: dom.window.requestAnimationFrame.bind(dom.window),
    cancelAnimationFrame: dom.window.cancelAnimationFrame.bind(dom.window),
  });
  const handle = mountProgram({
    flags: model,
    node: dom.window.document.querySelector<HTMLElement>("#app")!,
    program,
  });
  await handle.settle();
  const doc = dom.window.document;
  const status = (name: string) =>
    [...doc.querySelectorAll(".session")]
      .find((row) => row.querySelector(".session-title")?.textContent === name)
      ?.querySelector(".chat-status")?.textContent ?? "";
  assert.equal(status("Chat flag"), "review");
  assert.doesNotMatch(status("Chat kept"), /kept/);
  assert.doesNotMatch(status("Chat plain"), /review|kept/);
  assert.equal(
    doc.querySelector(".archive-count.review")?.textContent,
    "1 to review",
  );
  const headerButtons = [...doc.querySelectorAll("header .header-text")];
  assert.deepEqual(
    headerButtons.map((b) => b.textContent),
    ["Keep"],
  );
  assert.ok(doc.querySelector('header [aria-label="Delete chat"]'));
  handle.stop();
  dom.window.close();
});
