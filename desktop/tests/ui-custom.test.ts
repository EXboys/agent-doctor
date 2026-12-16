/**
 * Run from desktop/: node --import tsx tests/ui-custom.test.ts
 */
import assert from "node:assert/strict";

// Minimal DOM shim for pure applyUiCustomization verification.
const styleMap = new Map<string, string>();
const dataset: Record<string, string | undefined> = {};
const docEl = {
  dataset,
  style: {
    setProperty(name: string, val: string) {
      styleMap.set(name, val);
    },
    removeProperty(name: string) {
      styleMap.delete(name);
    },
    set fontSize(val: string) {
      styleMap.set("font-size", val);
    },
  },
};
const storage = new Map<string, string>([["agent-doctor-locale", "zh"]]);
(globalThis as unknown as Record<string, unknown>).localStorage = {
  getItem: (k: string) => storage.get(k) ?? null,
  setItem: (k: string, v: string) => storage.set(k, v),
};
(globalThis as unknown as Record<string, unknown>).document = {
  documentElement: docEl,
};

const { officialUiDefaults, applyUiCustomization, describeConflictItems, plainConflictLabel } =
  await import("../src/chat/ui-custom.ts");
const { t } = await import("../src/i18n.ts");

// 1. Official defaults leave inline CSS overrides clean.
const base = officialUiDefaults("0.1.101");
applyUiCustomization(base, "light");
assert.equal(styleMap.size, 0, "untouched official defaults should not set inline styles");
assert.equal(dataset.density, undefined);

// 2. Customized accent, width, density, and copy take effect immediately.
const custom = officialUiDefaults("0.1.101");
custom.appearance.light.accent = "#1f7a4c";
custom.appearance.radius_px = 8;
custom.layout.side_width_px = 210;
custom.layout.density = "compact";
custom.copy_zh["chat.customTitle"] = "我的专属界面";

let refreshed = 0;
applyUiCustomization(custom, "light", () => {
  refreshed += 1;
});
assert.equal(styleMap.get("--accent"), "#1f7a4c");
assert.equal(styleMap.get("--radius"), "8px");
assert.equal(styleMap.get("--chat-side-w"), "210px");
assert.equal(dataset.density, "compact");
assert.equal(t("chat.customTitle"), "我的专属界面");
assert.equal(refreshed, 1);

// 3. Switching to dark theme uses dark palette (untouched dark accent stays cleared).
applyUiCustomization(custom, "dark");
assert.equal(styleMap.get("--accent"), undefined);

// 4. Resetting back to official defaults clears all overrides.
applyUiCustomization(officialUiDefaults("0.1.101"), "light");
assert.equal(styleMap.size, 0);
assert.equal(dataset.density, undefined);
assert.equal(t("chat.customTitle"), "界面定制（更新不覆盖）");

// 5. Conflict fields become beginner-facing labels.
assert.equal(plainConflictLabel("appearance.light.accent"), "主题强调色");
assert.equal(plainConflictLabel("layout.side_width_px"), "侧栏宽度");
assert.equal(plainConflictLabel("settings.items.island.visible"), "设置项「灵动岛」");
assert.equal(
  describeConflictItems([
    "appearance.light.accent",
    "appearance.dark.accent",
    "layout.side_width_px",
  ]),
  "主题强调色、侧栏宽度",
);

console.log("ui-custom: ok");
