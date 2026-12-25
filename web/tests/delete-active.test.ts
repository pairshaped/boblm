import { test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { mountProgram } from "@pairshaped/hypertea/testing";
import {
  deleteConfirmation,
  initial,
  program,
  update,
  type Model,
} from "../src/app.ts";
import type { SessionInfo } from "../src/generated/contract.ts";

const chat = (id: string, archived: boolean): SessionInfo => ({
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
    turnActive: !archived,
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
const model: Model = {
  ...initial("t"),
  projects: [{ projectId: "p", name: "p", path: "/p", createdAt: 1 }],
  sessions: [chat("live", false), chat("old", true)],
  active: "live",
};

test("deleting a chat that is not archived asks first, and says a running chat is stopped", () => {
  const [, effects] = update(model, { type: "requestDelete" });
  const confirm = effects.find((e) => e.type === "confirmDelete");
  assert.ok(confirm && confirm.type === "confirmDelete");
  assert.equal(confirm.sessionId, "live");
  assert.equal(confirm.active, true);
  const text = deleteConfirmation(confirm);
  assert.match(text, /not archived, so if it is running it will be stopped/);
  assert.match(text, /permanently removed/);
});

test("the confirmation for an archived chat does not mention stopping", () => {
  const [, effects] = update(model, {
    type: "requestDeleteChat",
    sessionId: "old",
  });
  const confirm = effects.find((e) => e.type === "confirmDelete");
  assert.ok(confirm && confirm.type === "confirmDelete");
  assert.equal(confirm.active, false);
  assert.doesNotMatch(deleteConfirmation(confirm), /stopped/);
});

test("a confirmed delete of an active chat sends deleteSession", () => {
  const [, effects] = update(model, { type: "deleteChat", sessionId: "live" });
  assert.ok(
    effects.some((e) => e.type === "request" && e.name === "deleteSession"),
  );
});

test("the header offers Delete on an active chat as well as an archived one", async () => {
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
  const button = dom.window.document.querySelector<HTMLElement>(
    'button[aria-label="Delete chat"]',
  );
  assert.ok(button, "an active chat has a Delete button");
  button.dispatchEvent(new dom.window.MouseEvent("click", { bubbles: true }));
  await handle.settle();
  const confirm = handle
    .effects()
    .map((e) => e.effect)
    .find((e) => e.type === "confirmDelete");
  assert.ok(confirm && confirm.type === "confirmDelete" && confirm.active);
  handle.stop();
  dom.window.close();
});
