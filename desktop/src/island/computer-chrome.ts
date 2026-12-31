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
};

/**
 * Idle and finished computer control folds to a single status line unless the
 * user opened it, or something needs attention: a run, voice / duplex
 * listening, a dropped call, pause, error, or an open mode picker.
 */
export function islandComputerCollapsed(input: IslandComputerFoldInput): boolean {
  if (input.userExpanded || input.modesOpen) return false;
  if (input.armed || input.listening || input.liveActive || input.liveDropped) return false;
  return input.phase === "idle" || input.phase === "done";
}

/** True when the expanded panel may offer a "collapse" control (idle / finished only). */
export function islandComputerCanCollapse(input: IslandComputerFoldInput): boolean {
  return islandComputerCollapsed({ ...input, userExpanded: false, modesOpen: false });
}
