/**
 * Run from desktop/: node --import tsx tests/desktop-context-settings.test.ts
 */
import assert from "node:assert/strict";
import { parseHTML } from "linkedom";
import { readFileSync } from "node:fs";

const html = readFileSync(new URL("../chat.html", import.meta.url), "utf8");
const { document, window } = parseHTML(html);
const setGlobal = (key: string, value: unknown) =>
  Object.defineProperty(globalThis, key, { configurable: true, writable: true, value });
setGlobal("document", document);
setGlobal("window", window);

type Prefs = { enabled: boolean; paused: boolean; retention_minutes: number; allow_visual: boolean; exclude_apps: string[]; generation: number };
let prefs: Prefs = { enabled: true, paused: false, retention_minutes: 120, allow_visual: false, exclude_apps: [], generation: 1 };
let count = 0;
let accessibilityTrusted = true;
const calls: string[] = [];
const status = () => ({ prefs: { ...prefs, exclude_apps: [...prefs.exclude_apps] }, supported: true, accessibility_trusted: accessibilityTrusted, screen_capture_trusted: false, collector_running: prefs.enabled && !prefs.paused, snapshot_count: count });
Object.assign(window, {
  __TAURI_INTERNALS__: {
    invoke: async (cmd: string, args: Record<string, unknown> = {}) => {
      calls.push(cmd);
      if (cmd === "desktop_context_set_enabled_command") { prefs.enabled = Boolean(args.enabled); if (!prefs.enabled) count = 0; }
      if (cmd === "desktop_context_set_paused_command") prefs.paused = Boolean(args.paused);
      if (cmd === "desktop_context_set_retention_command") prefs.retention_minutes = Number(args.minutes);
      if (cmd === "desktop_context_set_allow_visual_command") prefs.allow_visual = Boolean(args.allow);
      if (cmd === "desktop_context_set_exclude_apps_command") prefs.exclude_apps = args.apps as string[];
      if (cmd === "desktop_context_clear_history_command") count = 0;
      return status();
    },
    transformCallback: () => 0,
  },
});

const mod = await import("../src/chat/desktop-context-settings");
const tick = () => new Promise((r) => setTimeout(r, 5));
const el = <T extends Element>(id: string) => document.querySelector(`#${id}`) as unknown as T;

// 卡片位于「不看也不点的软件」之后
const privacyCard = document.querySelector('[data-settings-item="computer_privacy"]')!.closest(".chat-settings-card")!;
assert.equal(privacyCard.nextElementSibling?.id, "chat-settings-desktop-context");

assert.equal(el<HTMLInputElement>("chat-settings-dc-enabled").hasAttribute("checked"), true, "初始界面默认开启");
assert.equal(el<HTMLElement>("chat-settings-dc-details").hidden, false);
assert.equal(el<HTMLInputElement>("chat-settings-dc-visual").hasAttribute("checked"), false);

// 以保存的用户选择为准：后端关闭时，界面同步为关闭
prefs.enabled = false;
mod.bindDesktopContextSettings();
await tick();
assert.equal(el<HTMLInputElement>("chat-settings-dc-enabled").checked, false, "保留用户关闭的选择");
assert.equal(el<HTMLElement>("chat-settings-dc-details").hidden, true);
assert.match(el<HTMLElement>("chat-settings-dc-status").textContent ?? "", /未开启/);

// 没有保存设置时，默认开启纯文字记忆
prefs.enabled = true;
await mod.syncDesktopContextSettings();
assert.equal(el<HTMLInputElement>("chat-settings-dc-enabled").checked, true, "默认开启");
assert.equal(el<HTMLElement>("chat-settings-dc-details").hidden, false);
assert.equal(el<HTMLInputElement>("chat-settings-dc-visual").checked, false);
assert.match(el<HTMLElement>("chat-settings-dc-status").textContent ?? "", /正在记住最近 2 小时/);
assert.equal(calls.some((cmd) => cmd.startsWith("desktop_context_set_")), false);

// 缺少辅助功能权限时静默提示，授权后自动更新
accessibilityTrusted = false;
calls.length = 0;
await mod.syncDesktopContextSettings();
assert.match(el<HTMLElement>("chat-settings-dc-status").textContent ?? "", /待开启辅助功能权限.*还没有在记录/);
assert.equal(el<HTMLElement>("chat-settings-dc-details").hidden, false);
assert.deepEqual(calls, ["desktop_context_get_status_command"]);
accessibilityTrusted = true;
await mod.syncDesktopContextSettings();
assert.match(el<HTMLElement>("chat-settings-dc-status").textContent ?? "", /正在记住最近 2 小时/);

// 用户关闭后可再次开启
const enabled = el<HTMLInputElement>("chat-settings-dc-enabled");
enabled.checked = false;
enabled.dispatchEvent(new window.Event("change"));
await tick(); await tick();
assert.equal(prefs.enabled, false);
assert.equal(el<HTMLElement>("chat-settings-dc-details").hidden, true);
assert.match(el<HTMLElement>("chat-settings-dc-status").textContent ?? "", /未开启/);

enabled.checked = true;
enabled.dispatchEvent(new window.Event("change"));
await tick(); await tick();
assert.ok(calls.includes("desktop_context_set_enabled_command"));
assert.equal(el<HTMLElement>("chat-settings-dc-details").hidden, false);
assert.match(el<HTMLElement>("chat-settings-dc-status").textContent ?? "", /正在记住最近 2 小时/);

// 暂停 / 恢复
count = 3;
el<HTMLElement>("chat-settings-dc-pause").click();
await tick(); await tick();
assert.equal(prefs.paused, true);
assert.equal(el<HTMLElement>("chat-settings-dc-pause").textContent, "恢复记录");
assert.match(el<HTMLElement>("chat-settings-dc-status").textContent ?? "", /已暂停.*3 条/);

// 保留 1 小时
(document.querySelector('[data-dc-retention="60"]') as unknown as HTMLElement).click();
await tick(); await tick();
assert.equal(prefs.retention_minutes, 60);

// 画面开关
const visual = el<HTMLInputElement>("chat-settings-dc-visual");
visual.checked = true;
visual.dispatchEvent(new window.Event("change"));
await tick(); await tick();
assert.equal(prefs.allow_visual, true);

// 排除应用增删
const input = el<HTMLInputElement>("chat-settings-dc-input");
input.value = "微信";
el<HTMLElement>("chat-settings-dc-add").click();
await tick(); await tick();
assert.deepEqual(prefs.exclude_apps, ["微信"]);
assert.equal(document.querySelectorAll("#chat-settings-dc-chips .chat-settings-chip").length, 1);
(document.querySelector("#chat-settings-dc-chips .chat-settings-chip button") as unknown as HTMLElement).click();
await tick(); await tick();
assert.deepEqual(prefs.exclude_apps, []);

// 清空
el<HTMLElement>("chat-settings-dc-clear").click();
await tick(); await tick();
assert.ok(calls.includes("desktop_context_clear_history_command"));

// 文案不含技术名词
const cardText = el<HTMLElement>("chat-settings-desktop-context").textContent ?? "";
for (const jargon of ["MCP", "SQLite", "FTS", "AX"]) assert.ok(!cardText.includes(jargon), jargon);

console.log("desktop-context-settings: ok");
