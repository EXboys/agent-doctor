/** Recorded desktop steps read as plain words. */

import assert from "node:assert/strict";
import { humanizeSkillSteps, skillAppName } from "../src/chat/skill-steps.ts";

assert.equal(humanizeSkillSteps("type -> key:enter", true), "输入文字 → 按回车");
assert.equal(
  humanizeSkillSteps("click:发送 -> menu:File/Save -> key:cmd+f", true),
  "点「发送」 → 选菜单「File/Save」 → 按 cmd+f",
);
assert.equal(humanizeSkillSteps("click: -> type:abc", true), "点一下 → 输入文字");
assert.equal(humanizeSkillSteps("click:Send", false), "Click “Send”");
assert.equal(humanizeSkillSteps("[file] 打开 {表格}", true), "[file] 打开 {表格}");

assert.equal(skillAppName("textedit 常用操作技能"), "Textedit");
assert.equal(skillAppName("微信 常用操作技能"), "微信");

console.log("skill-steps ok");
