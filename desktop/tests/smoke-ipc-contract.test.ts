/**
 * Smoke test 1: Rust <-> TypeScript IPC command & invoke-key contract check.
 * Runs in Node during `npm test` (no Rust toolchain needed) so any drift
 * between `desktop/src-tauri/src/lib.rs` and `desktop/src/ipc.ts` is caught
 * before runtime.
 */

import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";

const desktopDir = path.resolve(import.meta.dirname, "..");
const libRsPath = path.join(desktopDir, "src-tauri/src/lib.rs");
const brainRsPath = path.join(desktopDir, "src-tauri/src/commands/brain.rs");
const ipcTsPath = path.join(desktopDir, "src/ipc.ts");
const ipcDirPath = path.join(desktopDir, "src/ipc");

function readIpcSources(): string {
  const parts = [fs.readFileSync(ipcTsPath, "utf8")];
  if (fs.existsSync(ipcDirPath)) {
    const entries = fs
      .readdirSync(ipcDirPath)
      .filter((name) => name.endsWith(".ts"))
      .sort();
    for (const name of entries) {
      parts.push(fs.readFileSync(path.join(ipcDirPath, name), "utf8"));
    }
  }
  return parts.join("\n");
}

const libRs = fs.readFileSync(libRsPath, "utf8");
const brainRs = fs.readFileSync(brainRsPath, "utf8");
const ipcTs = readIpcSources();

function extractHandlerCommands(src: string): string[] {
  const start = src.indexOf("tauri::generate_handler!");
  assert.ok(start >= 0, "tauri::generate_handler! not found in lib.rs");
  const rest = src.slice(start);
  const end = rest.indexOf("])");
  assert.ok(end > 0, "tauri::generate_handler! end not found");
  const matches = rest.slice(0, end).match(/\b[a-z_]+_command\b/g) ?? [];
  return [...new Set(matches)].sort();
}

function extractIpcCommands(src: string): string[] {
  const matches = src.match(/["']([a-z_]+_command)["']/g) ?? [];
  return [...new Set(matches.map((m) => m.slice(1, -1)))].sort();
}

function snakeToCamel(s: string): string {
  return s.replace(/_([a-z])/g, (_, ch: string) => ch.toUpperCase());
}

function extractRustCommandParams(rsSrc: string, fnName: string): string[] {
  const re = new RegExp(`pub\\s+async\\s+fn\\s+${fnName}\\s*\\(([\\s\\S]*?)\\)\\s*->`);
  const m = rsSrc.match(re);
  assert.ok(m, `Rust command signature not found for ${fnName}`);
  const params: string[] = [];
  for (const part of m[1].split(",")) {
    const cleaned = part.trim();
    if (!cleaned) continue;
    const colon = cleaned.indexOf(":");
    if (colon < 0) continue;
    const name = cleaned.slice(0, colon).trim().replace(/^mut\s+/, "");
    // Skip Tauri injected handles (AppHandle, State, Window)
    const ty = cleaned.slice(colon + 1).trim();
    if (/\b(AppHandle|State|Window|WebviewWindow)\b/.test(ty)) continue;
    params.push(snakeToCamel(name));
  }
  return params.sort();
}

function extractIpcInvokeKeys(tsSrc: string, cmdName: string): string[] {
  const re = new RegExp(`invoke(?:<[^>]+>)?\\(\\s*["']${cmdName}["'](?:\\s*,\\s*\\{([\\s\\S]*?)\\})?\\s*\\)`);
  const m = tsSrc.match(re);
  assert.ok(m, `invoke("${cmdName}") not found in ipc.ts`);
  if (!m[1]) return [];
  const keys: string[] = [];
  for (const part of m[1].split(",")) {
    const cleaned = part.trim();
    if (!cleaned) continue;
    const key = cleaned.split(":")[0].trim();
    if (/^[a-zA-Z_][a-zA-Z0-9_]*$/.test(key)) {
      keys.push(key);
    }
  }
  return keys.sort();
}

// 1. Exact command-name parity between Rust generate_handler! and TS ipc.ts
const registered = extractHandlerCommands(libRs);
const declared = extractIpcCommands(ipcTs);
assert.deepEqual(
  declared,
  registered,
  "desktop/src/ipc.ts command names drifted from tauri::generate_handler!",
);
assert.ok(registered.length >= 20, `expected >= 20 commands, got ${registered.length}`);

// 2. Argument-key parity for resident brain & specialist dispatch commands
for (const cmd of [
  "proactive_brain_config_get_command",
  "proactive_brain_config_save_command",
  "proactive_dispatch_preview_command",
  "proactive_dispatch_run_command",
  "proactive_local_state_get_command",
  "proactive_dispatch_ledger_save_command",
  "proactive_schedule_bindings_save_command",
]) {
  assert.deepEqual(
    extractIpcInvokeKeys(ipcTs, cmd),
    extractRustCommandParams(brainRs, cmd),
    `invoke argument keys drifted for ${cmd}`,
  );
}

console.log(`smoke-ipc-contract: ok (${registered.length} commands verified)`);
