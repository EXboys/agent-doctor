#!/usr/bin/env node
// Cross-platform headless UI regression guard for the desktop frontend.
//
// Serves the built desktop/dist over localhost, opens it in headless
// Chrome/Chromium over the DevTools protocol (no extra npm dependency),
// stubs the minimal Tauri IPC globals, and checks real layout geometry for
// Windows and macOS chrome in dark and light themes.
//
// Usage (from desktop/, after npm run build): npm run test:ui
// Browser lookup: $CHROME_PATH, then Chrome/Chromium/Edge in the usual places.

import { createServer } from "node:http";
import { readFile, stat, mkdtemp, rm, access } from "node:fs/promises";
import { constants as fsConstants } from "node:fs";
import { spawn, spawnSync } from "node:child_process";
import { tmpdir } from "node:os";
import { dirname, extname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const desktopDir = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const distDir = join(desktopDir, "dist");

const UA = {
  windows:
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36",
  macos:
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36",
};
const OSES = ["windows", "macos"];
const THEMES = ["dark", "light"];

const failures = [];
let checks = 0;

function check(cond, label, detail) {
  checks += 1;
  if (cond) {
    console.log("  ok   " + label);
  } else {
    failures.push(label + (detail === undefined ? "" : " :: " + JSON.stringify(detail)));
    console.log("  FAIL " + label + (detail === undefined ? "" : " :: " + JSON.stringify(detail)));
  }
}

const round = (n) => Math.round(n * 10) / 10;
const fmt = (r) => (r ? [r.x, r.y, r.right, r.bottom].map(round).join(",") : "null");

function intersects(a, b) {
  if (!a || !b) return false;
  const w = Math.min(a.right, b.right) - Math.max(a.x, b.x);
  const h = Math.min(a.bottom, b.bottom) - Math.max(a.y, b.y);
  return w > 0.5 && h > 0.5;
}

async function exists(p) {
  try {
    await access(p, fsConstants.X_OK);
    return true;
  } catch {
    return false;
  }
}

async function findBrowser() {
  const candidates = [];
  if (process.env.CHROME_PATH) candidates.push(process.env.CHROME_PATH);
  if (process.platform === "darwin") {
    candidates.push(
      "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
      "/Applications/Chromium.app/Contents/MacOS/Chromium",
      "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
    );
  } else if (process.platform === "win32") {
    for (const base of [process.env["PROGRAMFILES"], process.env["PROGRAMFILES(X86)"], process.env.LOCALAPPDATA]) {
      if (!base) continue;
      candidates.push(join(base, "Google/Chrome/Application/chrome.exe"));
      candidates.push(join(base, "Microsoft/Edge/Application/msedge.exe"));
    }
  } else {
    for (const name of ["google-chrome", "google-chrome-stable", "chromium", "chromium-browser", "microsoft-edge", "microsoft-edge-stable"]) {
      const found = spawnSync("which", [name], { encoding: "utf8" });
      if (found.status === 0 && found.stdout.trim()) candidates.push(found.stdout.trim());
    }
  }
  for (const c of candidates) if (await exists(c)) return c;
  throw new Error("No Chrome/Chromium found. Set CHROME_PATH to a Chrome or Chromium binary.");
}

const MIME = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".json": "application/json",
  ".woff": "font/woff",
  ".woff2": "font/woff2",
};

async function serveDist() {
  try {
    await stat(join(distDir, "chat.html"));
  } catch {
    throw new Error("desktop/dist is missing. Run npm run build first.");
  }
  const server = createServer(async (req, res) => {
    const url = new URL(req.url ?? "/", "http://127.0.0.1");
    let file = join(distDir, decodeURIComponent(url.pathname));
    if (!file.startsWith(distDir)) {
      res.writeHead(403).end();
      return;
    }
    try {
      if ((await stat(file)).isDirectory()) file = join(file, "index.html");
      const body = await readFile(file);
      res.writeHead(200, { "content-type": MIME[extname(file)] ?? "application/octet-stream", "cache-control": "no-store" });
      res.end(body);
    } catch {
      res.writeHead(404).end("not found");
    }
  });
  await new Promise((r) => server.listen(0, "127.0.0.1", r));
  return { server, origin: "http://127.0.0.1:" + server.address().port };
}

// Minimal Tauri v2 globals so the pages boot in a plain browser.
// The island view is read from window.__uiIsland so tests can switch states.
const TAURI_STUB = `(() => {
  window.__uiIsland = { shown: true, expanded: false, title: "就绪", detail: "", attention: false, pending: null, rows: [] };
  let nextId = 0;
  const callbacks = new Map();
  window.__TAURI_INTERNALS__ = {
    metadata: { currentWindow: { label: "chat" }, currentWebview: { label: "chat", windowLabel: "chat" } },
    transformCallback(fn) { const id = ++nextId; callbacks.set(id, fn); return id; },
    unregisterCallback(id) { callbacks.delete(id); },
    convertFileSrc(path) { return path; },
    runCallback(id, payload) { const fn = callbacks.get(id); if (fn) fn(payload); },
    async invoke(cmd) {
      if (cmd === "current_island_view_command") return window.__uiIsland;
      if (cmd === "current_island_shot_command") return [];
      if (cmd === "plugin:event|listen") return ++nextId;
      if (/^list_|_list_|_clocks$|_drafts$|_computers_command$/.test(cmd)) return [];
      if (/companion_windows_state/.test(cmd)) return { resources: false, main: false, diagnose: false };
      if (cmd === "get_app_locale_command") return "zh-CN";
      if (cmd === "plugin:app|version") return "0.0.0";
      if (/is_fullscreen|is_maximized|is_visible|is_minimized/.test(cmd)) return false;
      if (/is_focused/.test(cmd)) return true;
      if (/scale_factor/.test(cmd)) return 1;
      if (/inner_size|outer_size/.test(cmd)) return { width: window.innerWidth, height: window.innerHeight };
      return null;
    },
  };
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener() {} };
})();`;

class Browser {
  constructor(proc, ws, profileDir) {
    this.proc = proc;
    this.ws = ws;
    this.profileDir = profileDir;
    this.nextId = 0;
    this.pending = new Map();
    this.listeners = [];
    ws.onmessage = (event) => {
      const msg = JSON.parse(event.data);
      if (msg.id && this.pending.has(msg.id)) {
        const { resolve: res, reject } = this.pending.get(msg.id);
        this.pending.delete(msg.id);
        if (msg.error) reject(new Error(msg.error.message));
        else res(msg.result);
      } else {
        for (const l of this.listeners) l(msg);
      }
    };
  }

  send(method, params = {}, sessionId) {
    return new Promise((res, reject) => {
      const id = ++this.nextId;
      const timer = setTimeout(() => {
        this.pending.delete(id);
        reject(new Error("CDP timeout: " + method));
      }, 20000);
      this.pending.set(id, {
        resolve: (v) => { clearTimeout(timer); res(v); },
        reject: (e) => { clearTimeout(timer); reject(e); },
      });
      this.ws.send(JSON.stringify({ id, method, params, sessionId }));
    });
  }

  async close() {
    try { this.ws.close(); } catch {}
    const exited = new Promise((r) => this.proc.once("exit", r));
    this.proc.kill();
    await Promise.race([exited, new Promise((r) => setTimeout(r, 3000))]);
    await rm(this.profileDir, { recursive: true, force: true, maxRetries: 5 }).catch(() => {});
  }
}

async function launchBrowser(binary) {
  const profileDir = await mkdtemp(join(tmpdir(), "ad-ui-regression-"));
  const args = [
    "--headless=new",
    "--remote-debugging-port=0",
    "--user-data-dir=" + profileDir,
    "--no-first-run",
    "--no-default-browser-check",
    "--disable-extensions",
    "--disable-background-networking",
    "--disable-component-update",
    "--disable-gpu",
    "--hide-scrollbars",
    "--force-device-scale-factor=1",
    "about:blank",
  ];
  if (process.platform === "linux") args.unshift("--disable-dev-shm-usage", "--no-sandbox");
  const proc = spawn(binary, args, { stdio: ["ignore", "ignore", "pipe"] });
  const wsUrl = await new Promise((res, reject) => {
    let buf = "";
    const timer = setTimeout(() => reject(new Error("Chrome did not expose DevTools: " + buf)), 30000);
    proc.stderr.on("data", (d) => {
      buf += d;
      const m = buf.match(/DevTools listening on (ws:\/\/\S+)/);
      if (m) { clearTimeout(timer); res(m[1]); }
    });
    proc.once("exit", (code) => { clearTimeout(timer); reject(new Error("Chrome exited early (" + code + "): " + buf)); });
  });
  const ws = new WebSocket(wsUrl);
  await new Promise((res, reject) => { ws.onopen = res; ws.onerror = () => reject(new Error("DevTools socket failed")); });
  return new Browser(proc, ws, profileDir);
}

class Page {
  constructor(browser, sessionId) {
    this.browser = browser;
    this.sessionId = sessionId;
    this.loaded = 0;
  }

  send(method, params) {
    return this.browser.send(method, params, this.sessionId);
  }

  async evaluate(expression) {
    const res = await this.send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
    if (res.exceptionDetails) {
      throw new Error("evaluate failed: " + (res.exceptionDetails.exception?.description ?? res.exceptionDetails.text));
    }
    return res.result.value;
  }

  async waitFor(expression, label, timeoutMs = 10000) {
    const start = Date.now();
    for (;;) {
      let ok = false;
      try { ok = await this.evaluate("Boolean(" + expression + ")"); } catch {}
      if (ok) return true;
      if (Date.now() - start > timeoutMs) throw new Error("timed out waiting for " + label);
      await new Promise((r) => setTimeout(r, 50));
    }
  }

  async settle() {
    await this.evaluate("document.fonts.ready.then(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(() => r(true)))))");
  }

  async open(url, { os, theme, width, height }) {
    await this.send("Emulation.setUserAgentOverride", { userAgent: UA[os] });
    await this.send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: false });
    await this.send("Emulation.setEmulatedMedia", {
      features: [
        { name: "prefers-reduced-motion", value: "reduce" },
        { name: "prefers-color-scheme", value: theme },
      ],
    });
    const before = this.loaded;
    await this.send("Page.navigate", { url });
    const start = Date.now();
    while (this.loaded === before) {
      if (Date.now() - start > 15000) throw new Error("timed out loading " + url);
      await new Promise((r) => setTimeout(r, 25));
    }
  }

  async resize(width, height) {
    await this.send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: false });
  }
}

async function newPage(browser, theme) {
  const { targetId } = await browser.send("Target.createTarget", { url: "about:blank" });
  const { sessionId } = await browser.send("Target.attachToTarget", { targetId, flatten: true });
  const page = new Page(browser, sessionId);
  browser.listeners.push((msg) => {
    if (msg.sessionId === sessionId && msg.method === "Page.loadEventFired") page.loaded += 1;
  });
  await page.send("Page.enable");
  await page.send("Runtime.enable");
  await page.send("Page.addScriptToEvaluateOnNewDocument", { source: TAURI_STUB });
  await page.send("Page.addScriptToEvaluateOnNewDocument", {
    source: "try { localStorage.setItem('ad.ask.theme', " + JSON.stringify(theme) + "); } catch (e) {}",
  });
  return page;
}

const RECT_HELPER = `(sel) => {
  const el = typeof sel === "string" ? document.querySelector(sel) : sel;
  if (!el) return null;
  const r = el.getBoundingClientRect();
  return { x: r.x, y: r.y, right: r.right, bottom: r.bottom, width: r.width, height: r.height };
}`;

async function testFilesRail(page, origin, os, theme) {
  const tag = "files rail [" + os + ", " + theme + "]";
  await page.open(origin + "/chat.html", { os, theme, width: 1280, height: 800 });
  await page.waitFor("document.querySelector('#chat-files-panel') && document.querySelector('#chat-main')", "chat shell");
  if (os === "windows") await page.waitFor("document.querySelector('.window-controls')", "Windows caption buttons");
  await page.settle();

  const env = await page.evaluate("({ os: document.documentElement.dataset.os, theme: document.documentElement.dataset.theme })");
  check(env.os === os, tag + ": page detects data-os=" + os, env);
  check(env.theme === theme, tag + ": page uses " + theme + " theme", env);

  // Put the files panel in the split + tree-collapsed state the app uses
  // (the panel only stays open with a workspace folder, which a browser lacks).
  await page.evaluate(`(() => {
    const panel = document.querySelector("#chat-files-panel");
    panel.hidden = false;
    panel.removeAttribute("data-tree-slide");
    panel.classList.add("is-tree-collapsed");
    const main = document.querySelector("#chat-main");
    main.classList.add("is-files-open", "is-files-split");
    return true;
  })()`);
  await page.settle();

  const geo = await page.evaluate(`(() => {
    const rect = ${RECT_HELPER};
    const visible = (el) => el && el.getClientRects().length > 0 && getComputedStyle(el).visibility !== "hidden";
    const controls = document.querySelector(".window-controls");
    return {
      tree: rect("#chat-files-tree"),
      treeVisible: visible(document.querySelector("#chat-files-tree")),
      pane: rect(".chat-files-tree-pane"),
      controls: visible(controls) ? rect(controls) : null,
      controlsH: parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--window-controls-h")) || 0,
      top: rect(".chat-top"),
      topControls: [...document.querySelectorAll(".chat-top button, .chat-top a, .chat-top input")]
        .filter(visible)
        .map((el) => ({ id: el.id || el.className, rect: rect(el) })),
      vw: window.innerWidth,
      vh: window.innerHeight,
    };
  })()`);

  check(geo.treeVisible && geo.tree && geo.tree.width > 0 && geo.tree.height > 0, tag + ": expand chevron is rendered", geo.tree);
  check(
    geo.tree && geo.tree.x >= 0 && geo.tree.right <= geo.vw + 0.5 && geo.tree.y >= 0 && geo.tree.bottom <= geo.vh + 0.5,
    tag + ": expand chevron is inside the viewport",
    { tree: fmt(geo.tree), vw: geo.vw },
  );
  check(geo.pane && geo.tree && geo.tree.x >= geo.pane.x - 0.5 && geo.tree.right <= geo.pane.right + 0.5, tag + ": expand chevron stays inside the collapsed rail", {
    tree: fmt(geo.tree),
    pane: fmt(geo.pane),
  });

  if (os === "windows") {
    check(Boolean(geo.controls), tag + ": Windows caption buttons are visible");
    check(!intersects(geo.tree, geo.controls), tag + ": expand chevron does not intersect the caption buttons", {
      tree: fmt(geo.tree),
      controls: fmt(geo.controls),
    });
    const limit = Math.max(geo.controlsH, geo.controls ? geo.controls.bottom : 0);
    check(geo.tree && geo.tree.y >= limit - 0.5, tag + ": expand chevron sits below --window-controls-h (" + limit + "px)", {
      tree: fmt(geo.tree),
    });
    const overlapping = geo.topControls.filter((c) => intersects(c.rect, geo.controls));
    check(overlapping.length === 0, tag + ": .chat-top controls do not overlap the caption buttons", overlapping.map((c) => c.id));
    check(geo.top && geo.controls && geo.top.right <= geo.controls.x + 0.5, tag + ": .chat-top ends before the caption buttons", {
      top: fmt(geo.top),
      controls: fmt(geo.controls),
    });
  } else {
    check(!geo.controls, tag + ": macOS draws no custom caption buttons");
    check(geo.tree && geo.pane && geo.tree.y < geo.pane.y + 40, tag + ": macOS keeps the chevron at the top of the rail", {
      tree: fmt(geo.tree),
      pane: fmt(geo.pane),
    });
  }
}

async function islandSnapshot(page) {
  return page.evaluate(`(() => {
    const rect = ${RECT_HELPER};
    const root = document.querySelector("#island");
    const body = document.querySelector(".island-body");
    const pill = document.querySelector(".island-pill");
    const shown = (el) => el && !el.hidden && el.getClientRects().length > 0 && getComputedStyle(el).display !== "none" && getComputedStyle(el).visibility !== "hidden";
    const content = [...document.querySelectorAll(".island-body *")]
      .filter((el) => shown(el) && (el.children.length === 0 ? (el.textContent || "").trim() || el.matches("button, input, svg, img") : false))
      .map((el) => ({ tag: el.id || el.className || el.tagName, rect: rect(el), text: (el.textContent || "").trim().slice(0, 30) }));
    return {
      os: document.documentElement.dataset.os,
      chip: document.documentElement.classList.contains("is-status-chip"),
      hidden: root.hidden,
      expanded: root.classList.contains("is-expanded"),
      cls: root.className,
      align: getComputedStyle(root).alignItems,
      root: rect(root),
      pill: rect(pill),
      pillShown: shown(pill),
      body: rect(body),
      bodyShown: shown(body),
      content,
      vw: window.innerWidth,
      vh: window.innerHeight,
    };
  })()`);
}

async function testIsland(page, origin, theme) {
  const tag = "island [windows, " + theme + "]";
  await page.open(origin + "/island.html", { os: "windows", theme, width: 320, height: 44 });
  await page.waitFor("document.querySelector('#island') && !document.querySelector('#island').hidden", "island shown");
  await page.settle();
  const collapsed = await islandSnapshot(page);
  check(collapsed.os === "windows" && collapsed.chip, tag + ": collapsed chip uses the Windows status chip", collapsed.cls);
  check(!collapsed.expanded, tag + ": collapsed chip is not expanded", collapsed.cls);
  check(!collapsed.cls.includes("is-shot"), tag + ": collapsed chip has no stray screenshot state", collapsed.cls);
  check(collapsed.pillShown && collapsed.pill.height > 0, tag + ": collapsed pill is visible", fmt(collapsed.pill));
  check(collapsed.align.match(/(?:flex|flow)-end$/) !== null, tag + ": collapsed chip keeps its bottom-aligned pill layout", collapsed.align);
  check(!collapsed.bodyShown, tag + ": collapsed chip hides the expanded body");

  // Native window grows to the card, then the page learns the expanded view
  // (directly or through the resize re-sync added for missed island-view events).
  await page.evaluate(`window.__uiIsland = { shown: true, expanded: true, title: "就绪", detail: "展开后的内容", attention: false, pending: null, rows: [] }; true`);
  await page.resize(420, 360);
  await page.evaluate("window.dispatchEvent(new Event('resize')); true");
  await page.waitFor("document.querySelector('#island').classList.contains('is-expanded')", "island expanded after resize", 5000).catch(() => {});
  await page.settle();
  const expanded = await islandSnapshot(page);
  check(expanded.expanded, tag + ": tall window shows the expanded card, not the collapsed chip", expanded.cls);
  check(expanded.align.match(/(?:flex|flow)-end$/) === null, tag + ": expanded card is not stuck in the bottom-aligned chip layout", expanded.align);
  check(expanded.bodyShown && expanded.body.height > 0, tag + ": expanded body is visible", fmt(expanded.body));
  check(
    expanded.body && expanded.body.y >= -0.5 && expanded.body.y < expanded.vh / 2 && expanded.body.bottom <= expanded.vh + 0.5,
    tag + ": expanded body starts in the top half and stays inside the viewport",
    { body: fmt(expanded.body), vh: expanded.vh },
  );
  const visibleContent = expanded.content.filter(
    (c) => c.rect.width > 0 && c.rect.height > 0 && c.rect.y >= -0.5 && c.rect.bottom <= expanded.vh + 0.5 && c.rect.x >= -0.5 && c.rect.right <= expanded.vw + 0.5,
  );
  check(visibleContent.length > 0, tag + ": expanded card has primary content visible inside the viewport", expanded.content.map((c) => c.tag + ":" + c.text));
  check(!expanded.pillShown, tag + ": expanded card hides the collapsed pill");

  // Fold back: the chip layout returns.
  await page.evaluate("window.__uiIsland = { ...window.__uiIsland, expanded: false }; true");
  await page.resize(320, 44);
  await page.evaluate("window.dispatchEvent(new Event('resize')); true");
  await page.waitFor("!document.querySelector('#island').classList.contains('is-expanded')", "island folded", 5000).catch(() => {});
  await page.settle();
  const folded = await islandSnapshot(page);
  check(!folded.expanded && folded.align.match(/(?:flex|flow)-end$/) !== null, tag + ": folding returns to the collapsed chip layout", { cls: folded.cls, align: folded.align });

  // A folded chip inside a card-sized window stays chip-sized.
  await page.resize(640, 420);
  await page.settle();
  const stranded = await islandSnapshot(page);
  check(stranded.pillShown && stranded.root.height <= 40 && stranded.root.width <= 200, tag + ": folded chip never fills a card-sized window", fmt(stranded.root));

  // The view arrives late without a resize; the page catches up on its own.
  await page.evaluate("window.__uiIsland = { ...window.__uiIsland, expanded: true }; true");
  await page.waitFor("document.querySelector('#island').classList.contains('is-expanded')", "island resynced", 5000).catch(() => {});
  const resynced = await islandSnapshot(page);
  check(resynced.expanded && resynced.root.height >= 400, tag + ": late view is picked up without a resize", resynced.cls);

  // Closing an idle card hides it outright.
  await page.evaluate("window.__uiIsland = { ...window.__uiIsland, shown: false, expanded: false }; window.dispatchEvent(new Event('resize')); true");
  await page.waitFor("document.querySelector('#island').hidden", "island hidden", 5000).catch(() => {});
  const hidden = await islandSnapshot(page);
  check(hidden.hidden && hidden.root.height === 0 && !hidden.pillShown, tag + ": hidden island paints nothing", fmt(hidden.root));

  await page.evaluate("window.__uiIsland = { ...window.__uiIsland, shown: true }; true");
  await page.resize(156, 28);
  await page.evaluate("window.dispatchEvent(new Event('resize')); true");
  await page.waitFor("!document.querySelector('#island').hidden", "island shown again", 5000).catch(() => {});
  await page.settle();
  const back = await islandSnapshot(page);
  check(back.pillShown && back.root.width === 156 && back.root.height === 28, tag + ": chip comes back after being hidden", fmt(back.root));
}

async function testDesktopContext(page, origin, os, theme, width) {
  const tag = "desktop context [" + os + ", " + theme + ", " + width + "px]";
  await page.open(origin + "/chat.html", { os, theme, width, height: 820 });
  await page.waitFor("document.querySelector('#chat-settings-open')", "chat shell");
  await page.settle();
  await page.evaluate("document.querySelector('#chat-settings-open').click(); true");
  await page.waitFor("!document.querySelector('#chat-settings').hidden", "settings open");
  await page.evaluate(`document.querySelector('[data-settings-nav="control"]').click(); true`);
  await page.waitFor("document.querySelector('#chat-settings-desktop-context') && document.querySelector('#chat-settings-desktop-context').getClientRects().length > 0", "desktop context card");
  await page.evaluate("document.querySelector('#chat-settings-desktop-context').scrollIntoView({ block: 'start' }); true");
  await page.settle();

  const geo = await page.evaluate(`(() => {
    const rect = ${RECT_HELPER};
    const card = document.querySelector("#chat-settings-desktop-context");
    const visible = (el) => el.getClientRects().length > 0 && getComputedStyle(el).visibility !== "hidden";
    const rows = [...card.querySelectorAll(":scope > .chat-settings-row, .chat-settings-dc-details > *")].filter(visible);
    const items = [];
    for (const row of rows) {
      for (const el of row.querySelectorAll(".chat-settings-copy > *, button, input, .chat-settings-tabs")) {
        if (!visible(el)) continue;
        if (el.matches(".chat-settings-copy > *") && !(el.textContent || "").trim() && !el.children.length) continue;
        items.push({ row: rows.indexOf(row), id: el.id || (el.textContent || "").trim().slice(0, 12) || el.className, rect: rect(el) });
      }
    }
    return {
      theme: document.documentElement.dataset.theme,
      card: rect(card),
      rows: rows.map((r) => ({ cls: r.className, rect: rect(r) })),
      items,
      vw: window.innerWidth,
      scrollW: card.scrollWidth,
      clientW: card.clientWidth,
    };
  })()`);

  check(geo.theme === theme, tag + ": settings render in " + theme + " theme", geo.theme);
  check(geo.card && geo.card.width > 0 && geo.card.height > 0, tag + ": card is rendered", fmt(geo.card));
  check(geo.rows.length === 6, tag + ": header row plus all 5 setting rows are laid out", geo.rows.map((r) => r.cls));
  let stacked = true;
  for (let i = 1; i < geo.rows.length; i += 1) {
    if (geo.rows[i].rect.y < geo.rows[i - 1].rect.bottom - 0.5) stacked = false;
    if (geo.rows[i].rect.height <= 0) stacked = false;
  }
  check(stacked, tag + ": rows stack vertically without overlapping", geo.rows.map((r) => fmt(r.rect)));

  const tooClose = [];
  const outside = [];
  for (const item of geo.items) {
    const left = item.rect.x - geo.card.x;
    const right = geo.card.right - item.rect.right;
    if (left < 12 - 0.5 || right < 12 - 0.5) tooClose.push({ id: item.id, left: round(left), right: round(right) });
    if (item.rect.y < geo.card.y - 0.5 || item.rect.bottom > geo.card.bottom + 0.5) outside.push({ id: item.id, rect: fmt(item.rect) });
  }
  check(geo.items.length >= 8, tag + ": row content and controls were measured", geo.items.length);
  check(tooClose.length === 0, tag + ": content and controls keep >= 12px clearance from the card edges", tooClose);
  check(outside.length === 0, tag + ": content and controls stay inside the card vertically", outside);
  check(geo.scrollW <= geo.clientW + 1, tag + ": card content does not overflow horizontally", { scrollW: geo.scrollW, clientW: geo.clientW });
  check(geo.card.x >= -0.5 && geo.card.right <= geo.vw + 0.5, tag + ": card fits the viewport width", { card: fmt(geo.card), vw: geo.vw });

  const overlaps = [];
  for (let i = 0; i < geo.items.length; i += 1) {
    for (let j = i + 1; j < geo.items.length; j += 1) {
      const a = geo.items[i];
      const b = geo.items[j];
      if (a.row !== b.row) continue;
      if (!intersects(a.rect, b.rect)) continue;
      const nested = (a.rect.x <= b.rect.x + 0.5 && a.rect.right >= b.rect.right - 0.5 && a.rect.y <= b.rect.y + 0.5 && a.rect.bottom >= b.rect.bottom - 0.5) ||
        (b.rect.x <= a.rect.x + 0.5 && b.rect.right >= a.rect.right - 0.5 && b.rect.y <= a.rect.y + 0.5 && b.rect.bottom >= a.rect.bottom - 0.5);
      if (!nested) overlaps.push([a.id, b.id]);
    }
  }
  check(overlaps.length === 0, tag + ": controls do not overlap row text or each other", overlaps);
}

async function main() {
  const started = Date.now();
  const binary = await findBrowser();
  console.log("browser: " + binary);
  const { server, origin } = await serveDist();
  const browser = await launchBrowser(binary);
  try {
    for (const theme of THEMES) {
      const page = await newPage(browser, theme);
      for (const os of OSES) {
        console.log("\n# files rail " + os + " " + theme);
        await testFilesRail(page, origin, os, theme);
      }
      console.log("\n# island windows " + theme);
      await testIsland(page, origin, theme);
      for (const os of OSES) {
        for (const width of [1180, 760]) {
          console.log("\n# desktop context " + os + " " + theme + " " + width);
          await testDesktopContext(page, origin, os, theme, width);
        }
      }
    }
  } finally {
    await browser.close();
    server.close();
  }
  const secs = ((Date.now() - started) / 1000).toFixed(1);
  console.log("");
  if (failures.length) {
    console.log(failures.length + " of " + checks + " UI regression checks failed (" + secs + "s):");
    for (const f of failures) console.log("  - " + f);
    process.exit(1);
  }
  console.log("all " + checks + " UI regression checks passed (" + secs + "s)");
}

main().catch((error) => {
  console.error(error && error.stack ? error.stack : error);
  process.exit(1);
});
