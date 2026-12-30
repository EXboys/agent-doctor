/**
 * Run from desktop/: node --import tsx tests/run-log.test.ts
 */
import type { ChatMessage } from "../src/chat/types";

const storage = new Map<string, string>();
Object.defineProperty(globalThis, "localStorage", {
  configurable: true,
  writable: true,
  value: {
    getItem: (key: string) => storage.get(key) ?? null,
    setItem: (key: string, value: string) => storage.set(key, value),
    removeItem: (key: string) => storage.delete(key),
  },
});
Object.defineProperty(globalThis, "navigator", {
  configurable: true,
  writable: true,
  value: { language: "zh" },
});

const { appendRunLogMessage } = await import("../src/chat/tool-records");
const { coveredRunLogPointers, isLogMessage, isRuntimeLog, isTransportDump, markTurnLogFailed, plainSavedStopNotice, runLogAlreadyHas, runLogFailureLabel, timedOutNotice, turnErrorIsSentence } = await import("../src/chat/format");

function assert(cond: boolean, msg: string) {
  if (!cond) throw new Error(msg);
  console.log(`ok - ${msg}`);
}

let next = 0;
const newId = () => `m${(next += 1)}`;
const user = (content: string): ChatMessage => ({ id: newId(), role: "user", content, at: 0 });

const messages: ChatMessage[] = [user("你好啊")];
appendRunLogMessage(messages, "[state-migrations] Plugin \"deepseek\" pending", newId);
appendRunLogMessage(messages, "[skills] Skipping escaped skill path outside its configured root", newId);
appendRunLogMessage(messages, "warn: something odd happened", newId);
assert(messages.length === 2, "every line of one turn lands in one saved log");
assert(messages[1].log === true && messages[1].role === "meta", "the saved log is marked as a log");
assert(messages[1].content.split("\n").length === 3, "the original lines are all kept");
appendRunLogMessage(messages, "warn: something odd happened", newId);
assert(messages[1].content.split("\n").length === 3, "the same line arriving again is not a second fact");
assert(runLogAlreadyHas("[AD Codex] CODEX_EXEC_AMBIGUOUS", "[AD Codex] CODEX_EXEC_AMBIGUOUS"), "a repeated failure line is already in the log");

messages.push(user("再试一次"));
appendRunLogMessage(messages, "[skills] again", newId);
assert(messages.length === 4, "the next turn starts its own log");

assert(isLogMessage(messages[1]), "a marked message is a log");
assert(
  isLogMessage({ role: "meta", content: "[skills] Skipping escaped skill path" }),
  "an older save is recognized by its shape",
);
assert(
  !isLogMessage({ role: "meta", content: "这台电脑上的 Hermes 太旧，这里还用不了。" }),
  "a sentence for the person is not a log",
);
assert(!isRuntimeLog("[1] 第一步"), "a numbered list item is not a log");
assert(isRuntimeLog("\u001b[31mfailed\u001b[0m"), "color codes mark a log");
assert(
  isTransportDump('MCP tool: failed (handshaking failed: HTTP 401: {"error":{"code":"token_expired"}})'),
  "an HTTP body is a transport dump",
);
assert(!isTransportDump("HTTP 200 ok"), "a status code without a body is not a dump");
const deepseekBody =
  'LLM HTTP 401 Unauthorized: {"error":{"message":"Authentication Fails, Your api key: ****e2e8 is invalid"}}';
assert(isTransportDump(deepseekBody), "a provider HTTP body is a transport dump");
assert(!turnErrorIsSentence(true, deepseekBody), "that body is not the sentence, even when marked plain");
assert(
  turnErrorIsSentence(true, "这台电脑上的 Hermes 太旧，这里还用不了。"),
  "a sentence marked plain stays the sentence",
);

const saved = [
  user("你好"),
  { id: "log", role: "meta" as const, content: "Installing Python dependencies failed", at: 0, log: true },
  { id: "ptr", role: "meta" as const, content: "这次没有回话。运行记录收在上面，点开可以看原文。再发一次试试。", at: 1 },
];
const covered = coveredRunLogPointers(saved);
assert(covered.failedLogs.has(1), "a log followed by the old pointer owns the failure");
assert(covered.hidden.has(2), "the old sentence is not shown again");
const onlyLog = coveredRunLogPointers([
  user("你好"),
  { id: "log2", role: "meta" as const, content: "Installing Python dependencies failed", at: 0, log: true },
]);
assert(onlyLog.failedLogs.has(1), "a log with no reply is the failure line");
const chatterOnly = coveredRunLogPointers([
  user("过程中需要点"),
  {
    id: "chatter",
    role: "meta" as const,
    content: '[claude-code:unrecognized_model] {"model":"GLM-5.3","query_source":"sdk"}',
    at: 0,
    log: true,
  },
]);
assert(!chatterOnly.failedLogs.has(1), "runtime chatter with no reply is not a failure");
assert(isRuntimeLog('[claude-code:unrecognized_model] {"model":"GLM-5.3","query_source":"sdk"}'), "a subsystem tag is a runtime log");
assert(markTurnLogFailed(saved), "marking finds this turn's log");
assert(saved[1].summary === "commandFailed", "the log row keeps the failure sentence");
assert(!markTurnLogFailed([user("只有一句")]), "a turn with no log is not marked");

const crowded = [
  "Reconnecting... 5/5",
  "2026-10-19T20:18:35.499978Z ERROR codex_api::endpoint::responses_websocket: failed to connect to websocket: Connection reset by peer (os error 54)",
  "exceeded retry limit, last status: 429 Too Many Requests, request id: 95339256-bbd9-424f-a213-108f167d3c2c",
].join("\n");
const crowdedLabel = runLogFailureLabel(crowded, "codex");
assert(crowdedLabel.includes("等一会儿"), `rate-limit log label: ${crowdedLabel}`);
assert(!crowdedLabel.includes("429") && !crowdedLabel.includes("websocket"), "the row hides the raw log");
assert(!crowdedLabel.includes("报错了"), "a rate limit is not the generic failure line");
const unknownLabel = runLogFailureLabel("Installing Python dependencies failed", "codex");
assert(unknownLabel.includes("Codex") && unknownLabel.includes("报错了"), `generic log label: ${unknownLabel}`);

const quotaLog = coveredRunLogPointers([
  user("今日计划"),
  { id: "said", role: "assistant" as const, content: "先核对一下。", at: 1 },
  { id: "quota", role: "meta" as const, content: "API Error: 402 额度用完了，官方对话先停一下。再买一档就能继续。", at: 2, log: true },
]);
assert(quotaLog.failedLogs.has(2), "a quota log owns the stop even after the turn already wrote a sentence");
const quotaLabel = runLogFailureLabel("API Error: 402 额度用完了，官方对话先停一下。再买一档就能继续。", "claude-code");
assert(quotaLabel.includes("官方额度用完了"), `quota log label: ${quotaLabel}`);
assert(!quotaLabel.includes("402") && !quotaLabel.includes("/tmp/"), "the quota row hides the raw error");
const buriedQuota = [
  "[skills] Skipping escaped skill path outside its configured root",
  "402 额度用完了，官方对话先停一下。再买一档就能继续。",
].join("\n");
const buriedLabel = runLogFailureLabel(buriedQuota, "openclaw");
assert(buriedLabel.includes("官方额度用完了"), `quota after a run log: ${buriedLabel}`);
assert(!buriedLabel.includes("skills") && !buriedLabel.includes("symlink"), "the row hides the startup log");
const skillsOnly = runLogFailureLabel("[skills] Skipping escaped skill path outside its configured root", "openclaw");
assert(skillsOnly.includes("OpenClaw") && skillsOnly.includes("报错了"), `skills-only label: ${skillsOnly}`);
assert(!skillsOnly.includes("skills") && !skillsOnly.includes("symlink"), "a startup log is not the sentence");

const answeredFetch = [
  user("你好"),
  {
    id: "fetch-log",
    role: "meta" as const,
    content: [
      "[skills] Skipping escaped skill path outside its configured root",
      "[provider-transport-fetch] [model-fetch] start provider=personal timeoutMs=undefined",
      "[provider-transport-fetch] [model-fetch] response status=200",
    ].join("\n"),
    at: 1,
    log: true,
  },
  { id: "hello", role: "assistant" as const, content: "你好！有什么可以帮你的吗？", at: 2 },
];
const answered = coveredRunLogPointers(answeredFetch);
assert(!answered.failedLogs.has(1), "a replied turn does not paint its fetch log as a failure");

const timeout = timedOutNotice({
  kind: "idle",
  quiet_sec: 600,
  elapsed_sec: 646,
  last_tool: "Bash: cd /Users/airlu/Documents/agent-doctor/desktop && npx tsc --noEmit > /tmp/tsc-now.txt",
});
assert(timeout.includes("10 分钟"), `timeout notice: ${timeout}`);
assert(!timeout.includes("Bash") && !timeout.includes("/tmp/") && !timeout.includes("npx"), "timeout notice hides the command");

const oldNotice = plainSavedStopNotice(
  "上一步是「Bash: cd /Users/airlu/Documents/agent-doctor/desktop && npx tsc --noEmit > /tmp/tsc-now.txt」。之后 10 分钟 没有新进展，所以先停下来。再发一条，可以接着做。",
);
assert(oldNotice.includes("10 分钟") && !oldNotice.includes("Bash") && !oldNotice.includes("/tmp/"), `rewritten stop notice: ${oldNotice}`);

console.log("run log ok");
