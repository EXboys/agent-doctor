import assert from "node:assert/strict";
import {
  consumeVoicePttPendingReply,
  markVoicePttPendingReply,
  summarizeForSpeech,
} from "../src/chat/voice/route";

// Images are removed before links so `![alt](url)` does not leak `!alt`.
assert.equal(
  summarizeForSpeech("看截图 ![screen](https://example.com/a.png) 并打开 [文档](https://example.com)。"),
  "看截图 并打开 文档。",
);

// Raw URLs, fenced code blocks, and markdown table separators are stripped.
assert.equal(
  summarizeForSpeech(
    "详情见 https://example.com/path?a=1\n```ts\nconst x = 1;\n```\n| 名称 | 状态 |\n| --- | --- |\n| 服务 | 正常 |",
  ),
  "详情见 名称 状态 服务 正常",
);

// Long Chinese text trims cleanly at a sentence boundary.
const longZh = `第一句话已经完成，用来测试中文朗读的截断边界。${"补充说明".repeat(50)}`;
const trimmed = summarizeForSpeech(longZh, 40);
assert.equal(trimmed, "第一句话已经完成，用来测试中文朗读的截断边界。");

// Pending PTT reply markers are scoped per session and consumed once.
markVoicePttPendingReply("s-1");
assert.equal(consumeVoicePttPendingReply("s-2"), false);
assert.equal(consumeVoicePttPendingReply("s-1"), true);
assert.equal(consumeVoicePttPendingReply("s-1"), false);

console.log("voice-ptt-reply ok");
