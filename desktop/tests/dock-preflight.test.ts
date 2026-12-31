import { mock } from "node:test";
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import {
  preflightMarksByRuntime,
  preflightReasonByRuntime,
  summarizePreflight,
  worstHealth,
} from "../src/dock/preflight-view";
import type { DockPreflightReport } from "../src/ipc/dock";

function report(partial: Partial<DockPreflightReport> & { runtimes: DockPreflightReport["runtimes"] }): DockPreflightReport {
  return {
    fingerprint: "fp",
    cached: false,
    ok: 0,
    warn: 0,
    error: 0,
    cooldowns: [],
    ...partial,
  };
}

describe("dock preflight view", () => {
  it("marks warn/error runtimes without touching ok ones", () => {
    const marks = preflightMarksByRuntime(
      report({
        ok: 1,
        warn: 1,
        error: 1,
        runtimes: [
          {
            runtimeId: "claude-code",
            displayName: "Claude Code",
            health: "ok",
            reason: "就绪",
            repairPreviewAvailable: true,
            sources: [],
          },
          {
            runtimeId: "codex",
            displayName: "Codex",
            health: "warn",
            reason: "冷却中",
            repairPreviewAvailable: true,
            sources: ["provider_cooldown"],
          },
          {
            runtimeId: "hermes",
            displayName: "Hermes",
            health: "error",
            reason: "缺配置",
            repairPreviewAvailable: true,
            sources: ["probe"],
          },
        ],
      }),
    );
    assert.deepEqual(marks, { codex: "warn", hermes: "error" });
    const reasons = preflightReasonByRuntime(
      report({
        runtimes: [
          {
            runtimeId: "hermes",
            displayName: "Hermes",
            health: "error",
            reason: "缺配置",
            repairPreviewAvailable: true,
            sources: ["probe"],
          },
        ],
      }),
    );
    assert.equal(reasons.hermes, "缺配置");
  });

  it("summarizes diagnostic counts", () => {
    const text = summarizePreflight(
      report({
        ok: 2,
        warn: 1,
        error: 1,
        runtimes: [],
      }),
      true,
    );
    assert.match(text, /异常 1/);
    assert.match(text, /警告 1/);
    assert.match(text, /正常 2/);
    assert.equal(
      summarizePreflight(report({ ok: 3, warn: 0, error: 0, runtimes: [] }), true),
      "全部正常（3）",
    );
  });

  it("computes worst health", () => {
    assert.equal(
      worstHealth([
        {
          runtimeId: "a",
          displayName: "A",
          health: "warn",
          reason: "",
          repairPreviewAvailable: true,
          sources: [],
        },
        {
          runtimeId: "b",
          displayName: "B",
          health: "error",
          reason: "",
          repairPreviewAvailable: true,
          sources: [],
        },
      ]),
      "error",
    );
  });
});

import type { PreflightHealth } from "../src/ipc/dock";

// TypeScript compiles imports before execution; the controller is loaded below.
const calls: { cmd: string; args: unknown }[] = [];
let handler: (cmd: string, args: unknown) => Promise<unknown> = async () => null;
Object.defineProperty(globalThis, "window", {
  configurable: true,
  writable: true,
  value: {
    __TAURI_INTERNALS__: {
      invoke: async (cmd: string, args: unknown) => {
        calls.push({ cmd, args });
        return handler(cmd, args);
      },
    },
  },
});
const { createDockPreflight, PREFLIGHT_START_DELAY_MS, PREFLIGHT_INTERVAL_MS } =
  await import("../src/dock/preflight.ts");

function rt(runtimeId: string, health: PreflightHealth, reason: string) {
  return { runtimeId, displayName: runtimeId, health, reason, repairPreviewAvailable: true, sources: [] };
}

const flush = () => new Promise<void>((resolve) => setImmediate(resolve));

describe("plain preflight reasons", () => {
  it("keeps plain Chinese and translates technical diagnostics", () => {
    const reasons = preflightReasonByRuntime(report({
      runtimes: [
        rt("a", "warn", "安装不完整，待修复"),
        rt("b", "warn", "profile mode=personal expects http://127.0.0.1, but b live is http://localhost"),
        rt("c", "error", "探针失败：permission denied /tmp/example"),
        rt("d", "error", ""),
        rt("e", "warn", "服务商「示例」冷却中（额度不足，约 30 秒）"),
        rt("f", "error", "invalid JSON: unexpected token；服务商「示例」冷却中（额度不足，约 30 秒）"),
        rt("g", "warn", "something unexpected"),
      ],
    }));
    assert.equal(reasons.a, "安装不完整，待修复");
    assert.equal(reasons.b, "这个智能体的连接设置与当前使用的服务不一致");
    assert.equal(reasons.c, "暂时无法检查这个智能体，请稍后在工具箱中查看");
    assert.match(reasons.d, /无法正常使用/);
    assert.equal(reasons.e, "服务商「示例」暂时不可用（额度不足），请稍后重试");
    assert.equal(reasons.f, "这个智能体的设置文件格式有误；服务商「示例」暂时不可用（额度不足），请稍后重试");
    assert.match(reasons.g, /设置可能有问题/);
    for (const value of Object.values(reasons)) {
      assert.doesNotMatch(value, /MCP|gateway|profile|http|探针/);
    }
  });

  it("uses the reason of the worst mark", () => {
    const reasons = preflightReasonByRuntime(report({
      runtimes: [rt("a", "error", "缺配置"), rt("a", "warn", "安装不完整，待修复")],
    }));
    assert.equal(reasons.a, "缺配置");
  });
});

describe("silent dock preflight", () => {
  it("checks after startup and periodically, without overlapping or redundant repaints", async () => {
    calls.length = 0;
    let changes = 0;
    const controller = createDockPreflight({ onChange: () => { changes++; } });
    const initial = report({ warn: 1, runtimes: [rt("codex", "warn", "安装不完整，待修复")] });
    let resolvePending: ((value: DockPreflightReport) => void) | undefined;
    handler = async () => initial;

    mock.timers.enable({ apis: ["setTimeout", "setInterval"] });
    try {
      controller.startAutoCheck();
      controller.startAutoCheck();
      assert.equal(PREFLIGHT_START_DELAY_MS, 2000);
      assert.equal(PREFLIGHT_INTERVAL_MS, 300000);
      mock.timers.tick(1999);
      assert.equal(calls.length, 0);
      mock.timers.tick(1);
      await flush();
      assert.deepEqual(calls, [{ cmd: "dock_preflight_command", args: { force: false } }]);
      assert.deepEqual(controller.getMarks(), { codex: "warn" });
      assert.equal(changes, 1);

      mock.timers.tick(PREFLIGHT_INTERVAL_MS);
      await flush();
      assert.equal(calls.length, 2);
      assert.equal(changes, 1);

      handler = async () => { throw new Error("temporary failure"); };
      mock.timers.tick(PREFLIGHT_INTERVAL_MS);
      await flush();
      assert.equal(calls.length, 3);
      assert.deepEqual(controller.getMarks(), { codex: "warn" });
      assert.equal(changes, 1);

      handler = () => new Promise((resolve) => { resolvePending = resolve; });
      mock.timers.tick(PREFLIGHT_INTERVAL_MS);
      assert.equal(calls.length, 4);
      mock.timers.tick(PREFLIGHT_INTERVAL_MS);
      await controller.runCheck(false);
      assert.equal(calls.length, 4);
      assert.ok(resolvePending);
      resolvePending(report({ ok: 1, runtimes: [rt("codex", "ok", "就绪")] }));
      await flush();
      assert.deepEqual(controller.getMarks(), {});
      assert.deepEqual(controller.getReasons(), {});
      assert.equal(changes, 2);

      handler = async () => initial;
      mock.timers.tick(PREFLIGHT_INTERVAL_MS);
      await flush();
      assert.equal(calls.length, 5);
      assert.deepEqual(controller.getMarks(), { codex: "warn" });
      assert.deepEqual(calls[4], { cmd: "dock_preflight_command", args: { force: false } });

      controller.stopAutoCheck();
      mock.timers.tick(PREFLIGHT_INTERVAL_MS * 2);
      await flush();
      assert.equal(calls.length, 5);

      controller.startAutoCheck();
      controller.stopAutoCheck();
      mock.timers.tick(PREFLIGHT_INTERVAL_MS);
      await flush();
      assert.equal(calls.length, 5);

      handler = async () => null;
      await controller.openRepair("codex");
      assert.deepEqual(calls[5], { cmd: "dock_open_repair_preview_command", args: { runtime: "codex" } });
    } finally {
      controller.stopAutoCheck();
      mock.timers.reset();
    }
  });
});
