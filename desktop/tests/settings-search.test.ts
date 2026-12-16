/**
 * Run from desktop/: node --import tsx tests/settings-search.test.ts
 */
import assert from "node:assert/strict";
import { collectVisibleSettingsSearchText } from "../src/chat/settings-shell.ts";

type FakeNode = {
  hidden?: boolean;
  textContent?: string;
  dataset: Record<string, string | undefined>;
  querySelectorAll?: (sel: string) => FakeNode[];
};

function asEl(node: FakeNode): HTMLElement {
  return node as unknown as HTMLElement;
}

const theme: FakeNode = {
  textContent: "颜色 问答页面的明暗",
  dataset: { settingsItem: "theme", settingsItemHidden: "0" },
};
const island: FakeNode = {
  hidden: true,
  textContent: "灵动岛 屏幕上方的状态条",
  dataset: { settingsItem: "island", settingsItemHidden: "1" },
};
const custom: FakeNode = {
  textContent: "界面定制",
  dataset: { settingsItem: "custom_shell", settingsItemHidden: "0" },
};

const nav: FakeNode = {
  textContent: "外观",
  dataset: { settingsNav: "appearance", settingsNavHidden: "0" },
};
const panel: FakeNode = {
  dataset: { settingsPanel: "appearance" },
  querySelectorAll: (sel: string) =>
    sel === "[data-settings-item]" ? [theme, island, custom] : [],
};

const blob = collectVisibleSettingsSearchText(asEl(nav), asEl(panel)).toLowerCase();
assert.match(blob, /外观/);
assert.match(blob, /颜色/);
assert.match(blob, /界面定制/);
assert.doesNotMatch(blob, /灵动岛/, "hidden island row must not match search");

nav.dataset.settingsNavHidden = "1";
assert.equal(collectVisibleSettingsSearchText(asEl(nav), asEl(panel)), "");

console.log("settings-search: ok");
