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

function assert(cond: boolean, msg: string) {
  if (!cond) throw new Error(msg);
}

assert(html.includes('classList.add("is-status-chip")'), "island.html marks the Windows chip before CSS");
assert(page.includes('classList.add("is-status-chip")'), "island page keeps the Windows chip class");
console.log("island-windows-chip ok");
