import createDOMPurify from "dompurify";
import { Marked } from "marked";
import type { Msg } from "./app.ts";

const escapeHtml = (text: string) =>
  text
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");

// Agent output is untrusted: raw HTML in the text is shown as text, and images are
// never fetched (a remote image is a tracking and exfiltration channel).
const parser = new Marked({
  gfm: true,
  renderer: {
    html: ({ text }) => escapeHtml(text),
    image: ({ text }) => escapeHtml(text),
    code: ({ text, lang }) => {
      const language = (lang ?? "").split(/\s/)[0]!.replace(/[^\w+#.-]/g, "");
      return `<div class="code-block"><button type="button" class="copy-code" aria-label="Copy code">Copy</button><pre><code${language ? ` class="language-${language}"` : ""}>${escapeHtml(text)}</code></pre></div>`;
    },
  },
});

type Purifier = ReturnType<typeof createDOMPurify>;
let purifier: { window: Window; instance: Purifier } | undefined;

/** Built on first use against the live window, so a missing window is an error, never unsanitized output. */
function sanitizer(): Purifier {
  const win = (globalThis as { window?: Window }).window;
  if (!win)
    throw new Error(
      "Markdown can only be rendered where a browser window exists to sanitize it with.",
    );
  if (purifier?.window !== win) {
    const instance = createDOMPurify(win as never);
    instance.addHook("afterSanitizeAttributes", (node) => {
      if (node.tagName === "A") {
        node.setAttribute("target", "_blank");
        node.setAttribute("rel", "noopener noreferrer");
      }
    });
    purifier = { window: win, instance };
  }
  return purifier.instance;
}

const cache = new Map<string, string>();
const cacheLimit = 400;

/** Rendering is pure in the text, so results are cached under a key naming the mode. */
function cached(key: string, render: () => string): string {
  const hit = cache.get(key);
  if (hit !== undefined) return hit;
  const html = render();
  if (cache.size >= cacheLimit) cache.delete(cache.keys().next().value!);
  cache.set(key, html);
  return html;
}

const sanitize = (html: string) =>
  sanitizer().sanitize(html, {
    FORBID_TAGS: ["style", "img", "form", "input", "textarea", "select"],
    FORBID_ATTR: ["style"],
  });

/** Sanitized HTML for an agent message. */
export function renderMarkdown(text: string): string {
  return cached(`block:${text}`, () =>
    sanitize(parser.parse(text, { async: false }))
      .replaceAll("<table>", '<div class="table-scroll"><table>')
      .replaceAll("</table>", "</table></div>"),
  );
}

/** Sanitized HTML for one line of agent text that sits inside other markup, such as a label. */
export function renderInlineMarkdown(text: string): string {
  return cached(`inline:${text}`, () =>
    sanitize(parser.parseInline(text, { async: false })),
  );
}

/** One listener on rendered markdown catches clicks on the copy buttons inside its code blocks. */
export function copyCodeClick(event: Event): Msg {
  const button = (event.target as Element | null)?.closest?.(
    "button.copy-code",
  );
  const code = button?.parentElement?.querySelector("code")?.textContent;
  return button && code != null
    ? { type: "copyText", text: code, source: button as HTMLElement }
    : { type: "noop" };
}
