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
