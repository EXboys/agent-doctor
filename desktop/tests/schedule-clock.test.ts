import assert from "node:assert/strict";
import test from "node:test";
import {
  alignOnceHhmmToServer,
  displayTimeFromServerMs,
  formatRelativeCountdown,
} from "../src/chat/schedule/clock.ts";

test("alignOnceHhmmToServer leaves hhmm untouched when skew is under 1 minute", () => {
  const localNow = new Date(2026, 11, 13, 17, 35, 0, 0).getTime();
  assert.equal(alignOnceHhmmToServer("17:40", localNow, 25_000), "17:40");
  assert.equal(alignOnceHhmmToServer("17:40", localNow, -30_000), "17:40");
});

test("alignOnceHhmmToServer shifts once hhmm when server clock is 5 minutes ahead", () => {
  const localNow = new Date(2026, 11, 13, 17, 35, 0, 0).getTime();
  const offsetMs = 5 * 60_000;
  assert.equal(alignOnceHhmmToServer("17:40", localNow, offsetMs), "17:45");
});

test("displayTimeFromServerMs converts server timestamp back to local clock perception", () => {
  const serverTarget = new Date(2026, 11, 13, 17, 45, 0, 0).getTime();
  const localExpected = new Date(2026, 11, 13, 17, 40, 0, 0).getTime();
  assert.equal(displayTimeFromServerMs(serverTarget, 5 * 60_000), localExpected);
  assert.equal(displayTimeFromServerMs(serverTarget, 10_000), serverTarget);
});

test("formatRelativeCountdown computes accurate countdown despite 5 minute skew", () => {
  const localNow = new Date(2026, 11, 13, 17, 35, 0, 0).getTime();
  const serverTarget = new Date(2026, 11, 13, 17, 45, 0, 0).getTime();
  const offsetMs = 5 * 60_000;
  assert.equal(formatRelativeCountdown(serverTarget, localNow, offsetMs, true), "5 分钟后");
  assert.equal(formatRelativeCountdown(serverTarget, localNow, offsetMs, false), "in 5m");
  assert.equal(formatRelativeCountdown(serverTarget - 10 * 60_000, localNow, offsetMs, true), null);
});
