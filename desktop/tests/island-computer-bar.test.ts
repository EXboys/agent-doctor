/**
 * Run from desktop/: node --import tsx tests/island-computer-bar.test.ts
 */
import {
  islandComputerBarPlan,
  islandComputerChrome,
  islandLiveDuplexReady,
} from "../src/island/computer-chrome";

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

const keysDomestic = { doubao: true, qwen: false, gemini: false, openai: false };
const keysNone = { doubao: false, qwen: false, gemini: false, openai: false };
assert(islandLiveDuplexReady(true, "domestic", keysDomestic), "domestic live talk needs a saved key");
assert(!islandLiveDuplexReady(false, "domestic", keysDomestic), "live talk stays off until it is turned on");
assert(!islandLiveDuplexReady(true, "domestic", keysNone), "live talk stays hidden without a key");
assert(
  islandLiveDuplexReady(true, "official", { ...keysNone, official: true }),
  "official live talk starts from the official tab",
);
assert(
  !islandLiveDuplexReady(true, "domestic", { ...keysNone, official: true }),
  "the China tab still needs its own key",
);
assert(
  !islandLiveDuplexReady(true, "overseas", { ...keysNone, official: true }),
  "the Global tab still needs its own key",
);
assert(islandLiveDuplexReady(true, "overseas", { gemini: true }), "overseas live talk uses the overseas key");
assert(!islandLiveDuplexReady(true, "overseas", keysDomestic), "overseas live talk ignores a domestic-only key");

const idlePlan = {
  computerUseOn: false,
  liveReady: false,
  armed: false,
  listening: false,
  liveActive: false,
  liveDropped: false,
  hasRecent: false,
  phase: "idle",
};
assert(!islandComputerBarPlan(idlePlan).visible, "idle island hides the computer strip by default");
assert(islandComputerBarPlan({ ...idlePlan, computerUseOn: true }).showComputer, "turning computer use on shows computer controls");
assert(!islandComputerBarPlan({ ...idlePlan, computerUseOn: true }).showDuplex, "computer use alone does not show the live-talk button");
assert(islandComputerBarPlan({ ...idlePlan, liveReady: true }).visible, "ready live talk shows its own entry");
assert(!islandComputerBarPlan({ ...idlePlan, liveReady: true }).showComputer, "ready live talk does not pretend the computer is in use");
assert(islandComputerBarPlan({ ...idlePlan, liveReady: true }).showDuplex, "ready live talk shows the wave button");
assert(islandComputerBarPlan({ ...idlePlan, armed: true, phase: "working" }).showComputer, "a running computer task stays visible");
assert(islandComputerBarPlan({ ...idlePlan, hasRecent: true, phase: "done" }).showComputer, "a just-finished task stays visible");
assert(islandComputerBarPlan({ ...idlePlan, phase: "paused" }).showComputer, "a paused task stays visible");
assert(islandComputerBarPlan({ ...idlePlan, phase: "error" }).showComputer, "an error stays visible");
assert(islandComputerBarPlan({ ...idlePlan, listening: true }).visible, "listening still shows the speak row");
assert(islandComputerBarPlan({ ...idlePlan, liveDropped: true }).showDuplex, "a dropped call stays on the strip");

console.log("island computer chrome ok");
