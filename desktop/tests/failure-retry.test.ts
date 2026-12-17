/**
 * Run from desktop/: node --import tsx tests/failure-retry.test.ts
 */
import assert from "node:assert/strict";
import {
  clearFailurePrompt,
  peekFailurePrompt,
  rememberFailurePrompt,
  resolveFailureRetryPrompt,
} from "../src/chat/failure-retry.ts";

rememberFailurePrompt("s1", "  帮我看看网关  ");
assert.equal(peekFailurePrompt("s1"), "帮我看看网关");
assert.equal(resolveFailureRetryPrompt("s1", "旧的一句"), "帮我看看网关");
assert.equal(resolveFailureRetryPrompt("s2", "会话里的上一句"), "会话里的上一句");
assert.equal(resolveFailureRetryPrompt("s3", "  "), null);

clearFailurePrompt("s1");
assert.equal(peekFailurePrompt("s1"), null);

rememberFailurePrompt("", "x");
rememberFailurePrompt("s1", "   ");
assert.equal(peekFailurePrompt("s1"), null);

console.log("failure-retry: ok");
