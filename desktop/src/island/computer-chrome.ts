export type IslandComputerChromeInput = {
  armed: boolean;
  listening: boolean;
  modesOpen: boolean;
  hasRecent: boolean;
};

export type IslandComputerChrome = {
  showLiveHeader: boolean;
  showIdleRow: boolean;
  showIdleGear: boolean;
  showModeChip: boolean;
  showModePicker: boolean;
  showNowCard: boolean;
};

/** Idle Island keeps the speak row. Modes and the live card appear only when needed. */
export function islandComputerChrome(input: IslandComputerChromeInput): IslandComputerChrome {
  const showNowCard = input.armed || input.hasRecent;
  const showLiveHeader = showNowCard;
  const showIdleRow = !input.armed || input.listening;
  // The live header already carries the settings gear.
  const showIdleGear = showIdleRow && !showLiveHeader;
  const showModeChip = showIdleRow && !input.listening;
  const showModePicker = input.modesOpen && showModeChip;
  return { showLiveHeader, showIdleRow, showIdleGear, showModeChip, showModePicker, showNowCard };
}

export type IslandComputerFoldInput = {
  armed: boolean;
  listening: boolean;
  liveActive: boolean;
  liveDropped: boolean;
  /** Phase shown on the bar (already "idle" once the finished linger was cleared). */
  phase: string;
  userExpanded: boolean;
  modesOpen: boolean;
  hasRecent: boolean;
};

/**
 * Idle is always a single row. A finished run also stays on one row until the
 * user opens its recent steps. Active states and the mode picker show the full panel.
 */
export function islandComputerCollapsed(input: IslandComputerFoldInput): boolean {
  if (input.modesOpen) return false;
  if (input.userExpanded && input.hasRecent) return false;
  if (input.armed || input.listening || input.liveActive || input.liveDropped) return false;
  return input.phase === "idle" || input.phase === "done" || input.phase === "error";
}

/** Only a finished run with recent content has anything to expand or collapse. */
export function islandComputerCanCollapse(input: IslandComputerFoldInput): boolean {
  return input.hasRecent && islandComputerCollapsed({ ...input, userExpanded: false, modesOpen: false });
}

export type IslandLiveKeyStatus = {
  doubao?: boolean;
  qwen?: boolean;
  gemini?: boolean;
  openai?: boolean;
  official?: boolean;
};

/** Live talk can start after it is turned on, on the selected official or custom line. */
export function islandLiveDuplexReady(
  enabled: boolean,
  region: string,
  keys: IslandLiveKeyStatus,
): boolean {
  if (!enabled) return false;
  if (region === "official") return Boolean(keys.official);
  if (region === "overseas") return Boolean(keys.gemini || keys.openai);
  return Boolean(keys.doubao || keys.qwen);
}

export type IslandComputerBarPlanInput = {
  computerUseOn: boolean;
  liveReady: boolean;
  armed: boolean;
  listening: boolean;
  liveActive: boolean;
  liveDropped: boolean;
  hasRecent: boolean;
  phase: string;
};

export type IslandComputerBarPlan = {
  visible: boolean;
  /** Computer title, mode, and settings. Off when the strip is only for live talk. */
  showComputer: boolean;
  showDuplex: boolean;
};

/**
 * Idle island stays quiet. Computer controls appear after the person turns
 * computer use on, or while a run still needs to be seen. Live talk appears
 * only after it is turned on and a key is saved.
 */
export function islandComputerBarPlan(input: IslandComputerBarPlanInput): IslandComputerBarPlan {
  const computerBusy =
    input.armed ||
    input.hasRecent ||
    input.phase === "paused" ||
    input.phase === "error" ||
    input.phase === "thinking" ||
    input.phase === "looking" ||
    input.phase === "working";
  const showComputer = input.computerUseOn || computerBusy;
  const showDuplex = input.liveReady || input.liveActive || input.liveDropped;
  const visible = showComputer || showDuplex || input.listening;
  return { visible, showComputer, showDuplex };
}
