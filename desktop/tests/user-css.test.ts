/**
 * Run from desktop/: node --import tsx tests/user-css.test.ts
 */
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { parseHTML } from "linkedom";


const storage = new Map<string, string>();
(globalThis as unknown as Record<string, unknown>).localStorage = {
  getItem: (k: string) => storage.get(k) ?? null,
  setItem: (k: string, v: string) => storage.set(k, v),
};

const { applyUserCss, USER_CSS_STYLE_ID, USER_CSS_HOOKS } = await import("../src/chat/user-css.ts");

function freshDoc(): Document {
  const { document } = parseHTML("<!doctype html><html><head></head><body></body></html>");
  return document as unknown as Document;
}

// 1. Injection creates <style id="ad-user-css"> with the CSS text.
{
  const doc = freshDoc();
  applyUserCss('[data-ad="sidebar"]{width:200px}', true, doc);
  const style = doc.getElementById(USER_CSS_STYLE_ID);
  assert.ok(style, "style element should be injected");
  assert.equal(style?.tagName.toLowerCase(), "style");
  assert.equal(style?.textContent, '[data-ad="sidebar"]{width:200px}');
  assert.equal(style?.parentNode, doc.head);
}

// 2. Live update replaces the text in place (no duplicate style tags).
{
  const doc = freshDoc();
  applyUserCss("a{}", true, doc);
  applyUserCss("b{}", true, doc);
  assert.equal(doc.querySelectorAll("#" + USER_CSS_STYLE_ID).length, 1);
  assert.equal(doc.getElementById(USER_CSS_STYLE_ID)?.textContent, "b{}");
}

// 3. Disable keeps nothing applied; re-enable restores.
{
  const doc = freshDoc();
  applyUserCss("a{}", true, doc);
  applyUserCss("a{}", false, doc);
  assert.equal(doc.getElementById(USER_CSS_STYLE_ID), null, "disabled CSS must be removed");
  applyUserCss("a{}", true, doc);
  assert.equal(doc.getElementById(USER_CSS_STYLE_ID)?.textContent, "a{}");
}

// 4. Clear / empty / missing CSS removes the style.
{
  const doc = freshDoc();
  applyUserCss("a{}", true, doc);
  applyUserCss("", true, doc);
  assert.equal(doc.getElementById(USER_CSS_STYLE_ID), null);
  applyUserCss("a{}", true, doc);
  applyUserCss(undefined, true, doc);
  assert.equal(doc.getElementById(USER_CSS_STYLE_ID), null);
  applyUserCss("   ", true, doc);
  assert.equal(doc.getElementById(USER_CSS_STYLE_ID), null);
}

// 5. CSS text is set as text, so a closing style tag cannot escape the element.
{
  const doc = freshDoc();
  applyUserCss("a{}</style><script>x()<\/script>", true, doc);
  assert.equal(doc.querySelectorAll("script").length, 0);
}

// 6. Stable data-ad hooks exist in the chat shell markup.
{
  const html = readFileSync(new URL("../chat.html", import.meta.url), "utf8");
  const bubbles = readFileSync(new URL("../src/chat/bubbles.ts", import.meta.url), "utf8");
  for (const hook of USER_CSS_HOOKS) {
    const inHtml = html.includes('data-ad="' + hook + '"');
    const inTs = bubbles.includes('dataset.ad = "' + hook + '"');
    assert.ok(inHtml || inTs, "missing stable hook data-ad=" + hook);
  }
  assert.match(html, /id="chat-custom-user-css-toggle"/);
  assert.match(html, /id="chat-custom-user-css-clear"/);
}

console.log("user-css tests passed");
