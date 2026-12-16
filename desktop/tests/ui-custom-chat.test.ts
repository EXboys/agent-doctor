/**
 * Run from desktop/: node --import tsx tests/ui-custom-chat.test.ts
 */
import assert from "node:assert/strict";
import { detectChatUiCustomIntent } from "../src/chat/ui-custom-chat.ts";

// Positive: natural language UI customization prompts
for (const prompt of [
  "字体放大一点、换成暖色背景",
  "把侧栏调窄一点",
  "换成护眼绿主题",
  "界面紧凑一点，圆角小一点",
  "Make the sidebar narrower",
  "/ui 柔和浅米色背景",
  "把设置里的灵动岛藏起来",
  "隐藏设置页的手机栏目",
  "hide the island row in settings page",
]) {
  const res = detectChatUiCustomIntent(prompt);
  assert.equal(res?.kind, "apply", `expected apply for: ${prompt}`);
}

// Positive: undo and reset
assert.deepEqual(detectChatUiCustomIntent("撤回刚才的界面修改"), { kind: "undo" });
assert.deepEqual(detectChatUiCustomIntent("/ui undo"), { kind: "undo" });
assert.deepEqual(detectChatUiCustomIntent("恢复默认界面"), { kind: "reset" });
assert.deepEqual(detectChatUiCustomIntent("reset app ui"), { kind: "reset" });

// Negative: coding / web / project prompts must NEVER be hijacked
for (const normal of [
  "帮我把 React 页面背景改成暖色",
  "修改 styles.css 里的侧栏宽度为 220px",
  "这个网站字体太小了怎么调",
  "帮我写一个深色主题切换组件",
  "项目里的界面配色为什么不生效",
  "你好，帮我总结今天的待办",
]) {
  assert.equal(detectChatUiCustomIntent(normal), null, `must not hijack: ${normal}`);
}

// Negative: messages with attachments or @mentions must not be hijacked
assert.equal(
  detectChatUiCustomIntent("换成护眼绿主题", { hasAttachments: true }),
  null,
);
assert.equal(
  detectChatUiCustomIntent("换成护眼绿主题", { hasMentions: true }),
  null,
);

console.log("ui-custom-chat: ok");
