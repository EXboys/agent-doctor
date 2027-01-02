/**
 * Run from desktop/: node --import tsx tests/island-windows-chip.test.ts
 * The Windows chip styles and click-to-open path stay off unless this class is set.
 */
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { chipViewMismatch } from "../src/island/chip-sync";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const html = readFileSync(join(root, "island.html"), "utf8");
const page = readFileSync(join(root, "src/island/page.ts"), "utf8");
const events = readFileSync(join(root, "src/island/events.ts"), "utf8");
const askView = readFileSync(join(root, "src/island/ask-view.ts"), "utf8");
const windowRs = readFileSync(join(root, "src-tauri/src/island/window.rs"), "utf8");

function assert(cond: boolean, msg: string) {
  if (!cond) throw new Error(msg);
}

assert(html.includes('classList.add("is-status-chip")'), "island.html marks the Windows chip before CSS");
assert(page.includes('classList.add("is-status-chip")'), "island page keeps the Windows chip class");
assert(events.includes('window.addEventListener("resize"'), "island reloads its view after the window resizes");
assert(events.includes("currentIslandView()"), "island resize sync reads the current view");
assert(events.includes("seq === viewSeq"), "island resize sync drops stale currentIslandView responses");
assert(!askView.includes("ignoreHover"), "losing focus on Windows is handled natively");
assert(/if \(!isStatusChip\(\)\) \{\s*root\?\.addEventListener\("mouseleave"/.test(events), "leaving the Windows card does not fold it");
assert(html.includes('id="island-fold"'), "the open Windows card has a fold button");

const updateIdx = windowRs.indexOf("guard.last_view = view.clone();");
const showIdx = windowRs.indexOf("show_island(app, chrome, hud_active);");
assert(
  updateIdx > 0 && showIdx > 0 && updateIdx < showIdx,
  "apply_once updates guard.last_view before show_island resizes the window",
);

// tao ignores `hide()` for the natively shown chip, so Windows hides it natively.
const chipRs = readFileSync(join(root, "src-tauri/src/island/windows_chip.rs"), "utf8");
assert(chipRs.includes("ShowWindow(hwnd, SW_HIDE)"), "Windows chip is hidden with a native ShowWindow");
assert(windowRs.split("hide_island_window(&window);").length === 3, "every hide path goes through hide_island_window");
assert(windowRs.includes("set_status_chip_click_through(window, click_through)"), "click-through bypasses tao on Windows");
assert(chipViewMismatch(false, 420), "folded chip in a card-sized window is a mismatch");
assert(chipViewMismatch(true, 28), "open card in a chip-sized window is a mismatch");
assert(!chipViewMismatch(false, 28) && !chipViewMismatch(true, 120), "matching sizes need no resync");
console.log("island-windows-chip ok");
