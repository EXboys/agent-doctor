/**
 * Standalone check for what a voice call says about itself (src/live-copy.ts).
 *
 * Run from desktop/:
 *   bash scripts/run-tests.sh tests/live-copy.test.ts
 */
import assert from "node:assert/strict";

const storage = new Map<string, string>([["agent-doctor-locale", "zh"]]);
Object.defineProperty(globalThis, "localStorage", {
  configurable: true,
  value: { getItem: (k: string) => storage.get(k) ?? null, setItem: () => {}, removeItem: () => {} },
});
Object.defineProperty(globalThis, "navigator", { configurable: true, value: { language: "zh-CN" } });

const { liveCost, liveErrorText, liveLastCall } = await import("../src/live-copy.ts");

assert.equal(liveCost({ region: "domestic", billedSecs: 200 }), "约 0.67 元");
assert.equal(liveCost({ region: "overseas", billedSecs: 600 }), "约 0.90 美元");
assert.equal(liveCost({ region: "domestic", billedSecs: 1 }), "约 0.01 元", "never shows zero for a paid call");
assert.equal(liveCost({ region: "domestic", billedSecs: 0 }), "", "a microphone test costs nothing");

const ended = { active: false, region: "domestic", elapsedSecs: 210, billedSecs: 200, endedIdle: false };
assert.equal(liveLastCall(ended as never), "上次聊了 3:30，约 0.67 元。");
assert.equal(
  liveLastCall({ ...ended, endedIdle: true } as never),
  "一直没人说话，已自动挂断。上次聊了 3:30，约 0.67 元。",
);
assert.equal(liveLastCall({ ...ended, active: true } as never), "");

const raw = "AVAudioEngine unavailable";
assert.ok(!liveErrorText(raw).includes(raw), "raw errors never reach the page");
assert.notEqual(liveErrorText("doubao_network"), liveErrorText("gemini_network"));

console.log("live-copy ok");
