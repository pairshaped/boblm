import { test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { mountProgram } from "@pairshaped/hypertea/testing";
import { initial, program, type Model } from "../src/app.ts";
import {
  parseCreateSession,
  parseSessionInfo,
  type SessionInfo,
} from "../src/generated/contract.ts";

const chat = (id: string, throwaway: boolean): SessionInfo => ({
  name: `Chat ${id}`,
  sessionId: id,
  workingDirectory: "/w",
  agentSessionId: null,
  agent: "claude",
  projectId: "p",
  createdAt: 1,
  ...(throwaway ? { throwaway: true } : {}),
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
});

test("the contract carries the throwaway flag both ways and defaults it off", () => {
  const request = parseCreateSession({
    sessionId: "t",
    projectId: "p",
    model: "sonnet",
    effort: null,
    throwaway: true,
  });
  assert.equal(request.throwaway, true);
  assert.equal(
    parseCreateSession({
      sessionId: "t",
      projectId: "p",
      model: "sonnet",
      effort: null,
    }).throwaway,
    undefined,
  );
  assert.equal(parseSessionInfo(chat("a", true)).throwaway, true);
  assert.equal(parseSessionInfo(chat("b", false)).throwaway, undefined);
});

test("the sidebar marks a throwaway chat and leaves other chats alone", async () => {
  const model: Model = {
    ...initial("t"),
    projects: [{ projectId: "p", name: "p", path: "/p", createdAt: 1 }],
    sessions: [chat("temp", true), chat("plain", false)],
    active: "plain",
  };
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
  const rows = new Map(
    [...dom.window.document.querySelectorAll(".session")].map((row) => [
      row.querySelector(".session-title")?.textContent ?? "",
      row,
    ]),
  );
  const marked = rows.get("Chat temp")!;
  assert.equal(marked.querySelector(".chat-status")?.textContent, "throwaway");
  assert.match(
    marked.querySelector(".chat-status")?.getAttribute("title") ?? "",
    /deleted instead of archived/,
  );
  assert.doesNotMatch(
    rows.get("Chat plain")!.querySelector(".chat-status")?.textContent ?? "",
    /throwaway/,
  );
  handle.stop();
  dom.window.close();
});
