/**
 * Run from desktop/: node --import tsx tests/settings-shell.test.ts
 */
import assert from "node:assert/strict";
import {
  officialSettingsShell,
  resolveSettingsShell,
  visibleSettingsNavIds,
} from "../src/chat/settings-shell.ts";
import type { UiCustomization } from "../src/ipc.ts";

const official = officialSettingsShell();
assert.equal(official.nav.appearance?.visible, true);
assert.equal(official.nav.voice?.visible, true);
assert.equal(official.nav.phrases?.visible, true);
assert.equal(official.nav.archive?.visible, true);
assert.equal(official.items.island?.visible, true);
assert.equal(official.items.read_comfort?.visible, true);
assert.equal(official.items.enter_send?.visible, true);
assert.equal(official.items.phrases?.visible, true);
assert.equal(official.items.import_chat?.visible, true);
assert.equal(official.items.archived?.visible, true);
assert.ok((official.items.phone_transcript?.order ?? 0) > 0);
assert.ok((official.items.phone_node?.order ?? 0) > 0);

const sparse = resolveSettingsShell({
  nav: { phone: { visible: false, order: 40 } },
  items: { island: { visible: false, order: 20 } },
});
assert.equal(sparse.nav.phone?.visible, false);
assert.equal(sparse.nav.appearance?.visible, true);
assert.equal(sparse.items.island?.visible, false);
assert.equal(sparse.items.custom_shell?.visible, true, "recovery row stays visible");

const allHidden = resolveSettingsShell({
  nav: {
    appearance: { visible: false, order: 10 },
    conversation: { visible: false, order: 20 },
    voice: { visible: false, order: 22 },
    phrases: { visible: false, order: 25 },
    control: { visible: false, order: 30 },
    phone: { visible: false, order: 40 },
    language: { visible: false, order: 50 },
    archive: { visible: false, order: 55 },
    feedback: { visible: false, order: 60 },
    about: { visible: false, order: 70 },
  },
  items: {},
});
assert.equal(allHidden.nav.appearance?.visible, true);

const custom: UiCustomization = {
  schema_version: 1,
  base_app_version: "0.1.101",
  appearance: { light: {}, dark: {}, radius_px: 14, font_scale: 1 },
  layout: { side_width_px: 250, content_width_px: 1080, density: "comfortable" },
  settings: {
    nav: { phone: { visible: false, order: 40 } },
    items: {},
  },
  copy_zh: {},
  copy_en: {},
};
const visible = visibleSettingsNavIds(custom);
assert.ok(!visible.includes("phone"));
assert.ok(visible.includes("appearance"));

console.log("settings-shell: ok");
