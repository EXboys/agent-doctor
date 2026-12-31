/**
 * Keep officialUiDefaults in lockstep with styles/chat/base.css and styles/tokens.css.
 * Run from desktop/: node --import tsx tests/ui-custom-defaults.test.ts
 */
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const storage = new Map<string, string>([["agent-doctor-locale", "zh"]]);
(globalThis as unknown as Record<string, unknown>).localStorage = {
  getItem: (k: string) => storage.get(k) ?? null,
  setItem: (k: string, v: string) => storage.set(k, v),
};
(globalThis as unknown as Record<string, unknown>).document = {
  documentElement: { style: { setProperty() {}, removeProperty() {} }, dataset: {} },
  querySelector: () => null,
  querySelectorAll: () => [],
};

const { officialUiDefaults } = await import("../src/chat/ui-custom.ts");

const cssPath = join(
  dirname(fileURLToPath(import.meta.url)),
  "../src/styles/chat/base.css",
);
// base.css pulls the shared status colors (--accent, --ok, --warn, --danger) from tokens.css.
const tokensCss = readFileSync(join(dirname(cssPath), "../tokens.css"), "utf8");
const css = `${tokensCss}\n${readFileSync(cssPath, "utf8")}`;

function block(source: string, selector: string): string {
  // Collect every `selector { ... }` block, since tokens.css and base.css both declare `:root`.
  const bodies: string[] = [];
  let from = 0;
  for (;;) {
    const at = source.indexOf(selector, from);
    if (at < 0) break;
    const open = source.indexOf("{", at);
    const close = source.indexOf("}", open);
    const between = source.slice(at + selector.length, open).trim();
    if (open > 0 && close > open && between === "") bodies.push(source.slice(open + 1, close));
    from = at + selector.length;
  }
  assert.ok(bodies.length, `missing ${selector} in base.css`);
  return bodies.join("\n");
}

function cssVar(body: string, name: string): string {
  const match = body.match(new RegExp(`(?:^|\\n)\\s*${name}:\\s*([^;]+);`));
  assert.ok(match, `missing ${name}`);
  const value = (match[1] ?? "").trim().toLowerCase();
  // Dark status colors alias the shared --*-on-dark tokens; compare the resolved value.
  const alias = value.match(/^var\((--[a-z0-9-]+)\)$/);
  return alias ? cssVar(css, alias[1] ?? "") : value;
}

function cssPx(body: string, name: string): number {
  const raw = cssVar(body, name);
  const match = raw.match(/^(\d+)px$/);
  assert.ok(match, `${name} should be px, got ${raw}`);
  return Number(match[1]);
}

const root = block(css, ":root");
const dark = block(css, 'html[data-theme="dark"]');
const defaults = officialUiDefaults("test");

assert.equal(defaults.appearance.light.bg?.toLowerCase(), cssVar(root, "--bg"));
assert.equal(defaults.appearance.light.panel?.toLowerCase(), cssVar(root, "--panel"));
assert.equal(defaults.appearance.light.side_bg?.toLowerCase(), cssVar(root, "--side-bg"));
assert.equal(
  defaults.appearance.light.composer_bg?.toLowerCase(),
  cssVar(root, "--composer-bg"),
);
assert.equal(defaults.appearance.light.text?.toLowerCase(), cssVar(root, "--text"));
assert.equal(defaults.appearance.light.muted?.toLowerCase(), cssVar(root, "--muted"));
assert.equal(defaults.appearance.light.accent?.toLowerCase(), cssVar(root, "--accent"));
assert.equal(
  defaults.appearance.light.user_bubble?.toLowerCase(),
  cssVar(root, "--user-bubble"),
);
assert.equal(defaults.appearance.radius_px, cssPx(root, "--radius"));
assert.equal(defaults.layout.side_width_px, cssPx(root, "--chat-side-w"));
assert.equal(defaults.layout.content_width_px, cssPx(root, "--chat-content-w"));

assert.equal(defaults.appearance.dark.bg?.toLowerCase(), cssVar(dark, "--bg"));
assert.equal(defaults.appearance.dark.panel?.toLowerCase(), cssVar(dark, "--panel"));
assert.equal(defaults.appearance.dark.side_bg?.toLowerCase(), cssVar(dark, "--side-bg"));
assert.equal(
  defaults.appearance.dark.composer_bg?.toLowerCase(),
  cssVar(dark, "--composer-bg"),
);
assert.equal(defaults.appearance.dark.text?.toLowerCase(), cssVar(dark, "--text"));
assert.equal(defaults.appearance.dark.muted?.toLowerCase(), cssVar(dark, "--muted"));
assert.equal(defaults.appearance.dark.accent?.toLowerCase(), cssVar(dark, "--accent"));
assert.equal(
  defaults.appearance.dark.user_bubble?.toLowerCase(),
  cssVar(dark, "--user-bubble"),
);

console.log("ui-custom-defaults: ok");
