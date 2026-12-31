/**
 * Run from desktop/: node --import tsx tests/island-computer-bar.test.ts
 */
import { islandComputerChrome } from "../src/island/computer-chrome";

function assert(cond: unknown, message: string): void {
  if (!cond) throw new Error(message);
}

const idle = islandComputerChrome({
  armed: false,
  listening: false,
  modesOpen: false,
  hasRecent: false,
});
assert(!idle.showLiveHeader, "idle hides the computer-control header");
assert(idle.showIdleRow, "idle keeps the speak row");
assert(idle.showIdleGear, "idle keeps its settings gear");
assert(idle.showModeChip, "idle keeps a compact mode chip");
assert(!idle.showModePicker, "idle hides the four mode tabs");
assert(!idle.showNowCard, "idle hides the live task card");

const modes = islandComputerChrome({
  armed: false,
  listening: false,
  modesOpen: true,
  hasRecent: false,
});
assert(modes.showModePicker, "tapping the chip reveals the mode tabs");

const listening = islandComputerChrome({
  armed: false,
  listening: true,
  modesOpen: true,
  hasRecent: false,
});
assert(listening.showIdleRow, "listening keeps the speak row");
assert(!listening.showModeChip, "listening hides the mode chip");
assert(!listening.showModePicker, "listening does not expand mode tabs");

const armed = islandComputerChrome({
  armed: true,
  listening: false,
  modesOpen: true,
  hasRecent: false,
});
assert(armed.showLiveHeader, "an active run shows the live header");
assert(armed.showNowCard, "an active run shows the live task card");
assert(!armed.showIdleRow, "an active run hides the idle speak row");
assert(!armed.showModePicker, "an active run does not keep mode tabs open");

const linger = islandComputerChrome({
  armed: false,
  listening: false,
  modesOpen: false,
  hasRecent: true,
});
assert(linger.showLiveHeader, "a just-finished run keeps the live header");
assert(linger.showNowCard, "a just-finished run keeps the task card");
assert(linger.showIdleRow, "a just-finished run still offers the speak row");
assert(linger.showModeChip, "a just-finished run still offers the mode chip");
assert(!linger.showIdleGear, "a just-finished run shows one settings gear, in the header");

console.log("island computer chrome ok");
