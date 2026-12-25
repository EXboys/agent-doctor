/**
 * Run from desktop/: node --import tsx tests/layout-rules.test.ts
 */
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { chatSideDefault, heroRoom, heroShouldShow, heroSpare, layout } from "../src/layout-rules.ts";

/** Follow the entry sheet's imports, in order, so a split keeps the same cascade. */
function readSheet(path: string): string {
  const text = readFileSync(path, "utf8");
  const imports = [...text.matchAll(/@import\s+["']([^"']+)["']/g)].map((match) => match[1]);
  if (imports.length === 0) return text;
  const dir = dirname(path);
  return imports.map((file) => readFileSync(join(dir, file), "utf8")).join("");
}

assert.equal(layout.homeEdgeMargin, 48);
assert.equal(layout.chatSide, 250);
assert.equal(layout.chatSideWindows, 272);

const screen = 1040;

assert.equal(chatSideDefault("windows"), layout.chatSideWindows);
assert.equal(chatSideDefault("macos"), layout.chatSide);
assert.equal(chatSideDefault(undefined), layout.chatSide);

// The big card appears when there is room, and stays inside the band.
assert.equal(heroShouldShow(heroRoom.show, false), true);
assert.equal(heroShouldShow(heroRoom.show - 1, false), false);
// Once painted it survives a shrinking window until the page is really tight.
assert.equal(heroShouldShow(heroRoom.show - 1, true), true);
assert.equal(heroShouldShow(heroRoom.hide + 1, true), true);
assert.equal(heroShouldShow(heroRoom.hide, true), false);
// No window height can flip the card twice: re-deciding keeps the answer.
for (let spare = 0; spare <= 400; spare += 4) {
  for (const shown of [true, false]) {
    const once = heroShouldShow(spare, shown);
    assert.equal(heroShouldShow(spare, once), once, `flip at spare=${spare}`);
  }
}
assert.ok(heroRoom.hide < heroRoom.show);

// The big block is taken back out before the room is judged, so a card that
// grows into the panel cannot shrink its own spare height.
assert.equal(heroSpare({ panel: 400, card: 300, hero: 0, gap: 0 }), 100);
assert.equal(heroSpare({ panel: 400, card: 300, hero: 80, gap: 12 }), 192);
// A card taller than the panel leaves no room, never a negative one to show.
assert.equal(heroSpare({ panel: 200, card: 300, hero: 0, gap: 0 }), -100);

const css = readSheet(join(dirname(fileURLToPath(import.meta.url)), "../src/chat.css"));

function block(source: string, selector: string): string {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const match = source.match(new RegExp(`${escaped}\\s*\\{([^}]*)\\}`));
  assert.ok(match, `missing ${selector}`);
  return match[1] ?? "";
}

function px(body: string, name: string): number {
  const match = body.match(new RegExp(`(?:^|\\n)\\s*${name}:\\s*(\\d+)px`));
  assert.ok(match, `missing ${name}`);
  return Number(match[1]);
}

const root = block(css, ":root");
assert.equal(px(root, "--chat-side-w"), layout.chatSide);
assert.equal(px(root, "--chat-split-chat-min"), layout.chatSplit);
assert.equal(px(root, "--chat-split-chat-w"), layout.chatSplit);
assert.equal(px(root, "--chat-splitter-w"), layout.splitter);

const windows = block(css, 'html[data-os="windows"]');
assert.equal(px(windows, "--chat-side-w"), layout.chatSideWindows);

// The Windows home fills the tall window: the agent card grows into the
// leftover height, and nothing shrinks below its content.
const styles = readSheet(join(dirname(fileURLToPath(import.meta.url)), "../src/styles.css"));

const winAgents = block(styles, 'html[data-os="windows"] .agents-main');
assert.match(winAgents, /flex:\s*1 0 auto/);
assert.match(winAgents, /min-height:\s*0/);

const winPanels = block(styles, 'html[data-os="windows"] .runtime-panels');
assert.match(winPanels, /display:\s*flex/);

const winCard = block(styles, 'html[data-os="windows"] .runtime-panels > article.runtime:last-of-type');
assert.match(winCard, /flex:\s*1 0 auto/);
assert.match(winCard, /min-height:\s*0/);

const winScrollbar = block(styles, 'html[data-os="windows"] .main-panels::-webkit-scrollbar');
assert.equal(px(winScrollbar, "width"), 8);

// Settings fills the window. The page itself scrolls; the outer pane only clips.
const settingsOpen = block(css, ".chat-main.is-settings .chat-settings");
assert.match(settingsOpen, /display:\s*flex/);
assert.match(settingsOpen, /height:\s*100%/);
assert.match(settingsOpen, /min-height:\s*0/);
const settingsMain = block(css, ".chat-settings-main");
assert.match(settingsMain, /overflow:\s*auto/);
assert.match(settingsMain, /min-height:\s*0/);
assert.match(settingsMain, /height:\s*100%/);

const comfort = block(css, 'html[data-read="comfort"] .chat-md');
assert.match(comfort, /line-height:\s*1\.8/);
const addHidden = block(css, ".chat-add-menu[hidden]");
assert.match(addHidden, /display:\s*none/);
const modelWrap = block(css, ".chat-composer-send .chat-model-wrap");
assert.match(modelWrap, /width:\s*max-content/);
const modelBtn = block(css, ".chat-composer-send .chat-model-btn");
assert.match(modelBtn, /(?:^|\n)\s*width:\s*auto/);
assert.doesNotMatch(modelBtn, /(?:^|\n)\s*width:\s*100%/);
const chatHtml = readFileSync(join(dirname(fileURLToPath(import.meta.url)), "../chat.html"), "utf8");
const addMenu = chatHtml.slice(chatHtml.indexOf('id="chat-add-menu"'), chatHtml.indexOf('id="chat-screenshot"'));
assert.match(addMenu, /id="chat-attach"/);
assert.match(addMenu, /id="chat-phrase-open"/);
assert.match(addMenu, /id="chat-phrase-menu"/);
assert.doesNotMatch(addMenu, /id="chat-mode-voice"/);
assert.doesNotMatch(chatHtml, /id="chat-phrase-open"[^>]*btn-composer-icon/);
assert.equal(chatHtml.split('id="chat-phrase-open"').length - 1, 1);
assert.doesNotMatch(addMenu, /id="chat-screenshot"/);
assert.doesNotMatch(addMenu, /id="chat-voice"/);
assert.doesNotMatch(addMenu, /id="chat-pick-skill"/);
assert.doesNotMatch(addMenu, /id="chat-context-meter"/);
assert.match(chatHtml, /id="chat-screenshot"/);
assert.match(chatHtml, /id="chat-voice"/);
assert.match(chatHtml, /id="chat-pick-skill"/);
assert.match(chatHtml, /id="chat-context-meter"/);
assert.match(chatHtml, /id="chat-elevated"/);
assert.ok(chatHtml.indexOf('id="chat-mode-voice"') > chatHtml.indexOf('id="chat-context-meter"'));
assert.ok(chatHtml.indexOf('id="chat-mode-voice"') < chatHtml.indexOf('id="chat-model-btn"'));
const narrowTop = block(css, ".chat-main.is-narrow .chat-top");
assert.match(narrowTop, /flex-wrap:\s*wrap/);

console.log("layout-rules.test.ts ok");
