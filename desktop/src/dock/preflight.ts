import {
  dockOpenRepairPreview,
  dockPreflight,
  type DockPreflightReport,
} from "../ipc/dock";
import {
  preflightMarksByRuntime,
  preflightReasonByRuntime,
  type PreflightMark,
} from "./preflight-view";

export const PREFLIGHT_START_DELAY_MS = 2_000;
export const PREFLIGHT_INTERVAL_MS = 5 * 60_000;

export interface DockPreflightController {
  getReport(): DockPreflightReport | null;
  getMarks(): Record<string, PreflightMark>;
  getReasons(): Record<string, string>;
  runCheck(force?: boolean): Promise<DockPreflightReport | null>;
  openRepair(runtime: string): Promise<void>;
  startAutoCheck(): void;
  stopAutoCheck(): void;
}

function visibleState(report: DockPreflightReport | null): string {
  return JSON.stringify([preflightMarksByRuntime(report), preflightReasonByRuntime(report)]);
}

export function createDockPreflight(opts: {
  onChange: () => void;
}): DockPreflightController {
  let report: DockPreflightReport | null = null;
  let busy = false;
  let scheduled = false;
  let initialTimer: ReturnType<typeof setTimeout> | null = null;
  let intervalTimer: ReturnType<typeof setInterval> | null = null;

  const api: DockPreflightController = {
    getReport: () => report,
    getMarks: () => preflightMarksByRuntime(report),
    getReasons: () => preflightReasonByRuntime(report),
    async runCheck(force = true) {
      if (busy) return report;
      busy = true;
      try {
        const result = await dockPreflight(force);
        const changed = visibleState(report) !== visibleState(result);
        report = result;
        if (changed) opts.onChange();
        return report;
      } catch {
        // Keep the last known badges; the next background check will retry.
        return null;
      } finally {
        busy = false;
      }
    },
    async openRepair(runtime: string) {
      await dockOpenRepairPreview(runtime);
    },
    startAutoCheck() {
      if (scheduled) return;
      scheduled = true;
      const check = () => {
        if (!busy) void api.runCheck(false);
      };
      initialTimer = setTimeout(() => {
        initialTimer = null;
        check();
        intervalTimer = setInterval(check, PREFLIGHT_INTERVAL_MS);
      }, PREFLIGHT_START_DELAY_MS);
    },
    stopAutoCheck() {
      if (initialTimer !== null) clearTimeout(initialTimer);
      if (intervalTimer !== null) clearInterval(intervalTimer);
      initialTimer = null;
      intervalTimer = null;
      scheduled = false;
    },
  };

  return api;
}
