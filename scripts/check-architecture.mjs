#!/usr/bin/env node
/**
 * Architecture guards: file line count (only shrink) and frontend import boundaries.
 * Run via scripts/check.sh architecture
 */
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const THRESHOLD = 500;
const SOURCE_EXTS = new Set([".ts", ".tsx", ".rs", ".css"]);
const SCAN_ROOTS = ["desktop/src", "crates", "cli/src", "desktop/src-tauri/src", "launcher/src"];
const ALLOWANCES_PATH = path.join(ROOT, "scripts/architecture/file-line-allowances.json");
const IMPORT_RULES_PATH = path.join(ROOT, "scripts/architecture/frontend-import-allowances.json");

function listSourceFiles() {
  const files = [];
  function walk(dir) {
    if (!fs.existsSync(dir)) return;
    for (const ent of fs.readdirSync(dir, { withFileTypes: true })) {
      const full = path.join(dir, ent.name);
      if (ent.isDirectory()) {
        if (ent.name === "node_modules" || ent.name === "target") continue;
        walk(full);
      } else if (SOURCE_EXTS.has(path.extname(ent.name))) {
        files.push(path.relative(ROOT, full).split(path.sep).join("/"));
      }
    }
  }
  for (const root of SCAN_ROOTS) walk(path.join(ROOT, root));
  return files;
}

function countLines(relPath) {
  const raw = fs.readFileSync(path.join(ROOT, relPath), "utf8");
  if (!raw) return 0;
  return raw.split("\n").length;
}

function checkFileLines() {
  const allowances = JSON.parse(fs.readFileSync(ALLOWANCES_PATH, "utf8"));
  const files = listSourceFiles();
  let failed = false;
  const shrinkCandidates = [];

  for (const rel of files) {
    const lines = countLines(rel);
    const allowed = allowances[rel];
    if (allowed === undefined) {
      if (lines > THRESHOLD) {
        console.error(`file-lines: ${rel} has ${lines} lines (new files must stay ≤ ${THRESHOLD})`);
        failed = true;
      }
      continue;
    }
    if (lines > allowed) {
      console.error(`file-lines: ${rel} has ${lines} lines but allowance is ${allowed} (only decrease allowed)`);
      failed = true;
    } else if (lines <= THRESHOLD && allowed > THRESHOLD) {
      shrinkCandidates.push(rel);
    }
  }

  for (const rel of Object.keys(allowances)) {
    if (!fs.existsSync(path.join(ROOT, rel))) {
      console.error(`file-lines: allowance entry for missing file ${rel}`);
      failed = true;
    }
  }

  if (shrinkCandidates.length) {
    console.log(
      `file-lines: ${shrinkCandidates.length} file(s) are now ≤ ${THRESHOLD} lines — consider trimming allowances:`,
    );
    for (const rel of shrinkCandidates.slice(0, 8)) console.log(`  - ${rel}`);
    if (shrinkCandidates.length > 8) console.log(`  … and ${shrinkCandidates.length - 8} more`);
  }

  if (!failed) console.log(`file-lines OK (${files.length} source files scanned)`);
  return !failed;
}

function globToRegExp(glob) {
  const escaped = glob.replace(/[.+^${}()|[\]\\]/g, "\\$&").replace(/\*\*/g, "§§").replace(/\*/g, "[^/]*").replace(/§§/g, ".*");
  return new RegExp(`^${escaped}$`);
}

function checkFrontendBoundaries() {
  const config = JSON.parse(fs.readFileSync(IMPORT_RULES_PATH, "utf8"));
  const rules = config.rules ?? [];
  let failed = false;
  const islandDir = path.join(ROOT, "desktop/src/island");
  const chatDir = path.join(ROOT, "desktop/src/chat");
  const importRe = /from\s+["']([^"']+)["']/g;

  function scanFile(absPath, relPath, scopeRe) {
    if (!scopeRe.test(relPath)) return;
    const text = fs.readFileSync(absPath, "utf8");
    for (const rule of rules) {
      const ruleScope = globToRegExp(rule.scopeGlob.replace(/\\/g, "/"));
      if (!ruleScope.test(relPath)) continue;
      let match;
      importRe.lastIndex = 0;
      while ((match = importRe.exec(text)) !== null) {
        const spec = match[1];
        if (!spec.startsWith(rule.fromPrefix)) continue;
        const allowed = (rule.allowImporters ?? []).includes(relPath);
        if (!allowed) {
          console.error(`import-boundary [${rule.id}]: ${relPath} must not import ${spec}`);
          failed = true;
        }
      }
    }
  }

  function walk(dir, baseRel) {
    for (const ent of fs.readdirSync(dir, { withFileTypes: true })) {
      const abs = path.join(dir, ent.name);
      const rel = path.join(baseRel, ent.name).split(path.sep).join("/");
      if (ent.isDirectory()) walk(abs, rel);
      else if (ent.name.endsWith(".ts")) {
        for (const rule of rules) scanFile(abs, rel, globToRegExp(rule.scopeGlob));
      }
    }
  }

  walk(islandDir, "desktop/src/island");
  walk(chatDir, "desktop/src/chat");

  if (!failed) console.log("import-boundaries OK");
  return !failed;
}

function runSelfTest() {
  const cases = [
    { rel: "desktop/src/island/backing.ts", spec: "../chat/store", rule: "island-to-chat-store", ok: false },
    { rel: "desktop/src/island/feed-view.ts", spec: "../chat/store", rule: "island-to-chat-store", ok: false },
    { rel: "desktop/src/chat/send.ts", spec: "../island/publish", rule: "chat-to-island", ok: false },
  ];
  for (const item of cases) {
    const rules = JSON.parse(fs.readFileSync(IMPORT_RULES_PATH, "utf8")).rules;
    const rule = rules.find((r) => r.id === item.rule);
    const allowed = rule.allowImporters.includes(item.rel);
    if (allowed !== item.ok) {
      console.error(`self-test failed for ${item.rel}`);
      return false;
    }
  }
  return true;
}

const arg = process.argv[2] ?? "all";
let ok = true;
if (arg === "self-test") {
  ok = runSelfTest();
} else {
  ok = checkFileLines() && checkFrontendBoundaries();
}
if (!ok) process.exit(1);