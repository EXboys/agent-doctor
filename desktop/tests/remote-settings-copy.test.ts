/**
 * Run from desktop/: node --import tsx tests/remote-settings-copy.test.ts
 *
 * The Projects page talks about another computer in words a beginner already has.
 * Technical connection steps stay behind “连不上时看这里”.
 */
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { en } from "../src/i18n/en.ts";
import { zh } from "../src/i18n/zh.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const html = readFileSync(join(root, "index.html"), "utf8");
const ui = readFileSync(join(root, "src/workspace-ui.ts"), "utf8");
const zhText = zh as Record<string, string>;
const enText = en as Record<string, string>;

assert.equal(zhText["remote.title"], "我的电脑");
assert.equal(enText["remote.title"], "My computers");
assert.match(html, /data-i18n="remote.title">我的电脑</);
assert.doesNotMatch(html, /客户端互联/);
assert.doesNotMatch(html, /未开放/);
assert.doesNotMatch(html, /未分享/);
assert.doesNotMatch(html, /旁边打开了 Agent Doctor/);
assert.match(html, /请在另一台打开 Agent Doctor，并登录同一个账号。/);
assert.match(html, /data-i18n="remote.nodeTitle"/);
assert.match(html, /data-i18n="remote.lanTitle"/);
assert.match(html, /data-i18n="remote.wanAdvancedTitle"/);

assert.equal(zhText["remote.shareClosed"], "未开启");
assert.equal(zhText["remote.shareOpen"], "已开启");
assert.equal(zhText["remote.wanOff"], "未开启");
assert.equal(zhText["remote.wanOn"], "已开启");
assert.equal(zhText["remote.nodeOn"], "已加入");
assert.equal(zhText["remote.nodeOff"], "未加入");
assert.match(zhText["remote.nearbyEmpty"] ?? "", /Agent Doctor/);
assert.match(zhText["remote.nearbyEmpty"] ?? "", /账号/);
assert.match(zhText["remote.wanEmpty"] ?? "", /外面可连/);
assert.equal(zhText["remote.connectClient"], "连上这台电脑");
assert.equal(zhText["remote.statusOk"], "已连上");
assert.equal(zhText["remote.statusFail"], "没连上");

const beginnerKeys = [
  "remote.title",
  "remote.nodeTitle",
  "remote.nodeDesc",
  "remote.lanTitle",
  "remote.lanDesc",
  "remote.shareClosed",
  "remote.shareOpen",
  "remote.nearbyEmpty",
  "remote.nearbyUse",
  "remote.wanTitle",
  "remote.wanOff",
  "remote.wanOn",
  "remote.wanEmpty",
  "remote.wanFailed",
  "remote.wanClient",
  "remote.serverTitle",
  "remote.connectClient",
  "remote.chatNotReady",
];

for (const key of beginnerKeys) {
  const text = zhText[key] ?? "";
  assert.ok(text, `${key} is missing`);
  assert.doesNotMatch(text, /客户端互联|SSH|端口|远程登录|路由器|\b22\b/, `${key} still uses technical words: ${text}`);
}

assert.match(zhText["remote.wanHelpOn"] ?? "", /远程登录/);
assert.match(html, /id="wan-help"/);
assert.match(html, /data-i18n="remote.wanHelp"/);
assert.match(html, /data-i18n="remote.user">登录名</);

assert.match(ui, /remote\.shareOpen/);
assert.match(ui, /remote\.shareClosed/);
assert.match(ui, /remote\.connectClient/);
assert.doesNotMatch(ui, /escapeHtml\(address\)/);
assert.doesNotMatch(ui, /data-nearby-use[\s\S]*project\.name/);
assert.match(ui, /remoteListEl\.hidden = true/);

console.log("remote settings copy stays in beginner words");
