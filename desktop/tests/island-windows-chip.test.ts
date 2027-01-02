/**
 * Run from desktop/: node --import tsx tests/island-windows-chip.test.ts
 * The Windows chip styles and click-to-open path stay off unless this class is set.
 */
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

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
assert(askView.includes("!windowExpanded"), "expanded Windows island window can still fold even if is-expanded lagged");

const updateIdx = windowRs.indexOf("guard.last_view = view.clone();");
const showIdx = windowRs.indexOf("show_island(app, chrome, hud_active);");
assert(
  updateIdx > 0 && showIdx > 0 && updateIdx < showIdx,
  "apply_once updates guard.last_view before show_island resizes the window",
);
console.log("island-windows-chip ok");
