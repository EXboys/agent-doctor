import assert from "node:assert/strict";
import {
  LONG_PASTE_CHARS,
  clipPastedText,
  isLongPaste,
  isPastedTextPath,
  pastedTextPromptBlock,
} from "../src/chat/long-paste.ts";

assert.equal(isLongPaste("a".repeat(LONG_PASTE_CHARS)), false);
assert.equal(isLongPaste("a".repeat(LONG_PASTE_CHARS + 1)), true);
assert.equal(isPastedTextPath("/tmp/cache/pasted-texts/paste-12.txt"), true);
assert.equal(isPastedTextPath("/tmp/notes.txt"), false);
assert.equal(clipPastedText("hello", 10), "hello");
assert.match(clipPastedText("abcdefghij", 4), /^abcd\n…$/);
assert.match(pastedTextPromptBlock("paste.txt", "日志正文"), /日志正文/);
console.log("long paste ok");
