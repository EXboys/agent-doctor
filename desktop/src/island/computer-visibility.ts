import { readComputerUseEnabled } from "../chat/hands-pref";
import { liveDuplexGetPrefs, liveDuplexKeyStatus } from "../ipc";
import { islandComputerBarPlan, islandLiveDuplexReady, type IslandComputerBarPlan } from "./computer-chrome";

let liveReady = false;
let liveReadyBusy = false;

export function islandComputerUseOn(): boolean {
  return readComputerUseEnabled();
}

/** Re-read whether live talk is turned on and keyed. Calls back only when that changes. */
export function refreshIslandLiveReady(onChange: () => void): void {
  if (liveReadyBusy) return;
  liveReadyBusy = true;
  void Promise.all([liveDuplexGetPrefs(), liveDuplexKeyStatus()])
    .then(([prefs, keys]) => {
      const next = islandLiveDuplexReady(Boolean(prefs.enabled), prefs.region, keys);
      if (next === liveReady) return;
      liveReady = next;
      onChange();
    })
    .catch(() => {})
    .finally(() => {
      liveReadyBusy = false;
    });
}

export function currentIslandComputerBarPlan(input: {
  armed: boolean;
  listening: boolean;
  liveActive: boolean;
  liveDropped: boolean;
  hasRecent: boolean;
  phase: string;
}): IslandComputerBarPlan {
  return islandComputerBarPlan({
    computerUseOn: readComputerUseEnabled(),
    liveReady,
    ...input,
  });
}
