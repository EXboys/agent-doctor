import assert from "node:assert/strict";
import test from "node:test";
import {
  appendAutonomyCheck,
  applyAutonomyPreset,
  buildAutonomyPrinciplesPrompt,
  decideAutoTrigger,
  defaultAutonomyConfig,
  defaultAutonomyState,
  detectAutonomyPreset,
  formatAutonomyCheckSentence,
  localDateStamp,
  recordAutonomyScan,
  remainingDailyScans,
  workspaceWatchShouldScan,
} from "../src/chat/proactive/autonomy";
import { buildProactivePrompt } from "../src/chat/proactive/runner";
import type { TaskSpec } from "../src/chat/proactive/types";

test("default autonomy config is opt-in (disabled) with 3-layer charter", () => {
  const zh = defaultAutonomyConfig("zh");
  const en = defaultAutonomyConfig("en");
  assert.equal(zh.enabled, false);
  assert.equal(en.enabled, false);
  assert.equal(zh.charter.worldview.length, 3);
  assert.equal(zh.charter.values.length, 4);
  assert.equal(zh.charter.conduct.length, 4);
  assert.equal(en.charter.worldview.length, 3);
  assert.equal(en.charter.values.length, 4);
  assert.equal(en.charter.conduct.length, 4);
  assert.equal(zh.quietHours.enabled, true);
  assert.equal(zh.triggers.dailyFirstActive, true);
  assert.equal(zh.triggers.workspaceChanges, true);
});

test("buildAutonomyPrinciplesPrompt formats worldview, values, conduct, and custom note", () => {
  const cfg = defaultAutonomyConfig("zh");
  cfg.customNote = "周末不要打扰我，只盯发布前风险";
  const text = buildAutonomyPrinciplesPrompt(cfg);
  assert.match(text, /主动助手宪章/);
  assert.match(text, /一、世界观/);
  assert.match(text, /二、价值观/);
  assert.match(text, /三、行为准则/);
  assert.match(text, /用户额外偏好：周末不要打扰我，只盯发布前风险/);
});

test("decideAutoTrigger blocks when disabled, quiet hours, or pending plan exists", () => {
  const nowDay = new Date("2026-12-13T10:30:00");
  const nowNight = new Date("2026-12-13T23:15:00");
  const cfg = defaultAutonomyConfig("zh");
  const state = defaultAutonomyState();

  assert.equal(
    decideAutoTrigger({
      config: cfg,
      state,
      now: nowDay,
      hasPendingPlan: false,
      busy: false,
      workspaceChanged: true,
    }).shouldRun,
    false,
  );

  cfg.enabled = true;
  const quiet = decideAutoTrigger({
    config: cfg,
    state,
    now: nowNight,
    hasPendingPlan: false,
    busy: false,
    workspaceChanged: true,
  });
  assert.equal(quiet.shouldRun, false);
  assert.equal(quiet.reason, "quiet_hours");

  const pending = decideAutoTrigger({
    config: cfg,
    state,
    now: nowDay,
    hasPendingPlan: true,
    busy: false,
    workspaceChanged: true,
  });
  assert.equal(pending.shouldRun, false);
  assert.equal(pending.reason, "pending_plan_exists");
});

test("decideAutoTrigger fires daily_first_active once per day and workspace_changes after cooldown", () => {
  const now = new Date("2026-12-13T10:30:00");
  const cfg = defaultAutonomyConfig("zh");
  cfg.enabled = true;
  const state = defaultAutonomyState();

  const first = decideAutoTrigger({
    config: cfg,
    state,
    now,
    hasPendingPlan: false,
    busy: false,
    workspaceChanged: false,
  });
  assert.equal(first.shouldRun, true);
  if (first.shouldRun) assert.equal(first.trigger, "daily_first_active");

  const afterDaily = recordAutonomyScan(state, "daily_first_active", now);
  const idle = decideAutoTrigger({
    config: cfg,
    state: afterDaily,
    now,
    hasPendingPlan: false,
    busy: false,
    workspaceChanged: false,
  });
  assert.equal(idle.shouldRun, false);

  const wsSoon = decideAutoTrigger({
    config: cfg,
    state: afterDaily,
    now,
    hasPendingPlan: false,
    busy: false,
    workspaceChanged: true,
  });
  assert.equal(wsSoon.shouldRun, false);
  assert.equal(wsSoon.reason, "workspace_cooldown");

  const later = new Date(now.getTime() + 91 * 60_000);
  const wsLater = decideAutoTrigger({
    config: cfg,
    state: afterDaily,
    now: later,
    hasPendingPlan: false,
    busy: false,
    workspaceChanged: true,
  });
  assert.equal(wsLater.shouldRun, true);
  if (wsLater.shouldRun) assert.equal(wsLater.trigger, "workspace_changes");

  state.lastDailyDate = localDateStamp(now);
  state.lastWorkspaceTriggerMs = now.getTime() - 10 * 60_000;
  state.lastTriggerAtMs = now.getTime() - 10 * 60_000;
  const cooling = decideAutoTrigger({
    config: cfg,
    state,
    now,
    hasPendingPlan: false,
    busy: false,
    workspaceChanged: true,
  });
  assert.equal(cooling.shouldRun, false);
  assert.equal(cooling.reason, "workspace_cooldown");
});

test("remembering the project for the first time does not start a scan", () => {
  assert.equal(workspaceWatchShouldScan({ changed: true, reason: "first_run" }), false);
  assert.equal(workspaceWatchShouldScan({ changed: false, reason: "unchanged" }), false);
  assert.equal(workspaceWatchShouldScan({ changed: true, reason: "changed" }), true);
});

test("appendAutonomyCheck keeps one line for a repeated look and formats a plain sentence", () => {
  const first = { atMs: Date.parse("2026-12-13T18:24:00"), kind: "look" as const, reason: "unchanged" };
  const again = { atMs: Date.parse("2026-12-13T18:25:00"), kind: "look" as const, reason: "unchanged" };
  const scan = { atMs: Date.parse("2026-12-13T18:26:00"), kind: "scan" as const, reason: "scan_ok" };
  const once = appendAutonomyCheck([], first);
  const refreshed = appendAutonomyCheck(once, again);
  assert.equal(refreshed.length, 1);
  assert.equal(refreshed[0]?.atMs, again.atMs);
  const withScan = appendAutonomyCheck(refreshed, scan);
  assert.deepEqual(
    withScan.map((entry) => entry.reason),
    ["scan_ok", "unchanged"],
  );
  assert.equal(formatAutonomyCheckSentence(again, true), "18:25 看过，项目没有新改动。");
  assert.equal(
    formatAutonomyCheckSentence({ ...scan, reason: "scan_failed", detail: "网络中断。" }, true),
    "18:26 巡检没做成。网络中断。",
  );
});

test("buildProactivePrompt injects operating principles when provided", () => {
  const spec: TaskSpec = {
    id: "sched-daily",
    title: "今日计划",
    mode: "plan",
    prompt: "检查项目状态",
    schedule: { kind: "recurring", freq: "daily", hhmm: "09:00", weekdays: "", tz: "Asia/Shanghai" },
    target: { clientId: "c1", projectName: "desktop", runtime: null },
    gate: { kind: "none" },
    permission: "readonly",
    notify: { enabled: false, channel: "none", respectQuietHours: true },
  };
  const prompt = buildProactivePrompt({
    spec,
    principlesSection: buildAutonomyPrinciplesPrompt(defaultAutonomyConfig("zh")),
  });
  assert.match(prompt, /主动助手宪章/);
  assert.match(prompt, /一、世界观/);
  assert.match(prompt, /克制 > 勤快/);
  assert.match(prompt, /检查项目状态/);
  assert.match(prompt, /默认保持安静/);
});

test("beginner autonomy presets map cleanly and preserve custom charter and note", () => {
  const base = defaultAutonomyConfig("zh");
  base.enabled = true;
  base.customNote = "周末别找我";
  assert.equal(detectAutonomyPreset(base), "watchful");

  const daily = applyAutonomyPreset(base, "daily");
  assert.equal(daily.triggers.dailyFirstActive, true);
  assert.equal(daily.triggers.workspaceChanges, false);
  assert.equal(daily.customNote, "周末别找我");
  assert.equal(detectAutonomyPreset(daily), "daily");

  const quiet = applyAutonomyPreset(daily, "quiet");
  assert.equal(quiet.triggers.dailyFirstActive, false);
  assert.equal(quiet.triggers.workspaceChanges, false);
  assert.equal(quiet.enabled, true);
  assert.equal(detectAutonomyPreset(quiet), "quiet");

  const watchful = applyAutonomyPreset(quiet, "watchful");
  assert.equal(watchful.triggers.dailyFirstActive, true);
  assert.equal(watchful.triggers.workspaceChanges, true);
  assert.equal(detectAutonomyPreset(watchful), "watchful");
});

test("decideAutoTrigger enforces daily automatic scan limit and resets next day", () => {
  const cfg = defaultAutonomyConfig("zh");
  cfg.enabled = true;
  cfg.dailyScanLimit = 2;
  let state = defaultAutonomyState();

  const t1 = new Date("2026-12-14T09:00:00");
  assert.equal(remainingDailyScans(cfg, state, t1), 2);
  state = recordAutonomyScan(state, "daily_first_active", t1);
  assert.equal(remainingDailyScans(cfg, state, t1), 1);

  const t2 = new Date("2026-12-14T11:30:00");
  state = recordAutonomyScan(state, "workspace_changes", t2);
  assert.equal(remainingDailyScans(cfg, state, t2), 0);

  const t3 = new Date("2026-12-14T15:00:00");
  const blocked = decideAutoTrigger({
    config: cfg,
    state,
    now: t3,
    hasPendingPlan: false,
    busy: false,
    workspaceChanged: true,
  });
  assert.equal(blocked.shouldRun, false);
  assert.equal(blocked.reason, "daily_limit_reached");
  assert.match(
    formatAutonomyCheckSentence({ atMs: t3.getTime(), kind: "look", reason: "daily_limit_reached" }, true),
    /已用完/,
  );

  // Next local day resets the budget automatically.
  const nextMorning = new Date("2026-12-15T09:00:00");
  assert.equal(remainingDailyScans(cfg, state, nextMorning), 2);
  const allowed = decideAutoTrigger({
    config: cfg,
    state,
    now: nextMorning,
    hasPendingPlan: false,
    busy: false,
    workspaceChanged: false,
  });
  assert.equal(allowed.shouldRun, true);
});
