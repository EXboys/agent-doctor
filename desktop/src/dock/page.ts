import "./dock.css";
import "./dock-actions.css";
import { bindAppTheme } from "../theme";

bindAppTheme();
import { bindDockDrag } from "./drag";
import { bindDockFileDrop } from "./file-drop";
import { listen } from "@tauri-apps/api/event";
import { setAgentBrandIcon } from "../agent-brand";
import {
  dockCompanionState,
  dockDropFiles,
  dockOpenAsk,
  dockResize,
  dockToggleMain,
  fetchRuntimeCatalog,
  runDoctor,
} from "../ipc";
import { createDockPreflight } from "./preflight";
import { listChatStore, loadChatSession } from "../ipc/chat";
import { contextUsagePercent } from "../chat/context";
import type { DockCompanionState } from "../ipc/dock";
import { subscribeTaskRuns } from "../task-runs-client";
import type { DoctorReport, TaskRun } from "../types";
import {
  buildDockAgents,
  computeDockWindowHeight,
  type DockAgentItem,
  type DockCatalogEntry,
} from "./state";

const RING_RADIUS = 18.5;
const RING_CIRCUMFERENCE = 2 * Math.PI * RING_RADIUS;

const isZh = (): boolean => (navigator.language || "zh").toLowerCase().startsWith("zh");

const agentsEl = document.querySelector<HTMLElement>("#dock-agents");
const toolboxBtn = document.querySelector<HTMLButtonElement>("#dock-toolbox");
const gripEl = document.querySelector<HTMLElement>("#dock-grip");
const foldBtn = document.querySelector<HTMLButtonElement>("#dock-fold");
const capsuleEl = document.querySelector<HTMLElement>("#dock-capsule");
const COLLAPSED_KEY = "agent-doctor.dock.collapsed.v1";

function readCollapsed(): boolean {
  try {
    return localStorage.getItem(COLLAPSED_KEY) === "1";
  } catch {
    return false;
  }
}

let collapsed = readCollapsed();
let resizeQueue = Promise.resolve();

let currentReport: DoctorReport | null = null;
let currentCatalog: DockCatalogEntry[] = [];
let currentRuns: TaskRun[] = [];
let contextByRuntime: Record<string, number> = {};
let lastUsedByRuntime: Record<string, number> = {};
let activeAskRuntime: string | null = null;
let askOpen = false;
let lastHeight = 0;

const preflight = createDockPreflight({
  onChange: () => {
    paint();
  },
});

function ringSvg(progress: number): string {
  const clamped = Math.max(0.08, Math.min(1, progress));
  const offset = RING_CIRCUMFERENCE * (1 - clamped);
  return `<svg class="dock-ring" viewBox="0 0 42 42" aria-hidden="true">
    <circle class="dock-ring-track" cx="21" cy="21" r="${RING_RADIUS}" />
    <circle
      class="dock-ring-arc"
      cx="21"
      cy="21"
      r="${RING_RADIUS}"
      stroke-dasharray="${RING_CIRCUMFERENCE.toFixed(2)}"
      stroke-dashoffset="${offset.toFixed(2)}"
    />
  </svg>`;
}

function renderItem(item: DockAgentItem): HTMLButtonElement {
  const btn = document.createElement("button");
  btn.type = "button";
  btn.className = "dock-agent-btn";
  btn.dataset.runtime = item.id;
  btn.dataset.status = item.status;
  btn.classList.toggle("is-empty", item.progress <= 0);
  btn.classList.toggle("is-chat-active", askOpen && activeAskRuntime === item.id);
  const mark = preflight.getMarks()[item.id];
  let preflightReason = "";
  if (mark) {
    btn.dataset.preflight = mark;
    preflightReason = preflight.getReasons()[item.id] ||
      (mark === "error"
        ? (isZh() ? "这个智能体目前无法正常使用" : "This agent currently cannot run")
        : (isZh() ? "这个智能体的设置可能有问题" : "This agent may have a configuration issue"));
    btn.title = `${item.tooltip} · ${preflightReason}`;
    btn.setAttribute("aria-label", btn.title);
  } else {
    delete btn.dataset.preflight;
    btn.title = item.tooltip;
    btn.setAttribute("aria-label", item.tooltip);
  }
  btn.innerHTML = ringSvg(item.progress);
  if (mark) {
    const badge = document.createElement("span");
    badge.className = "dock-preflight-badge";
    badge.setAttribute("role", "button");
    badge.tabIndex = 0;
    const badgeTip = isZh()
      ? `${preflightReason}（点击查看诊断列表）`
      : `${preflightReason} (click to view diagnostics)`;
    badge.title = badgeTip;
    badge.setAttribute("aria-label", badgeTip);
    const openDiagnostics = (event: Event) => {
      event.preventDefault();
      event.stopPropagation();
      void preflight.openRepair(item.id).catch(() => {});
    };
    badge.addEventListener("mousedown", (event) => {
      event.stopPropagation();
    });
    badge.addEventListener("click", openDiagnostics);
    badge.addEventListener("keydown", (event) => {
      if (event.key === "Enter" || event.key === " ") {
        openDiagnostics(event);
      }
    });
    btn.appendChild(badge);
  }

  const iconWrap = document.createElement("span");
  iconWrap.className = "dock-icon";
  setAgentBrandIcon(iconWrap, item.id);
  btn.appendChild(iconWrap);

  btn.addEventListener("click", () => {
    const opening = activeAskRuntime !== item.id || !askOpen;
    if (opening) {
      companionVersion++;
      pendingOpens++;
      activeAskRuntime = item.id;
      askOpen = true;
      syncActiveIndicator();
    }
    void dockOpenAsk(item.id)
      .catch(() => {})
      .finally(() => {
        if (opening) pendingOpens--;
        return fetchCompanionState();
      });
  });
  return btn;
}

function paint(): void {
  if (!agentsEl) return;
  const zh = isZh();
  const items = buildDockAgents({
    report: currentReport,
    catalog: currentCatalog,
    runs: currentRuns,
    contextByRuntime,
    lastUsedByRuntime,
    activeRuntime: activeAskRuntime,
    zh,
  });

  const prevScrollTop = collapsed ? agentsEl.scrollTop : 0;
  agentsEl.replaceChildren(...items.map(renderItem));
  agentsEl.scrollTop = collapsed ? prevScrollTop : 0;
  capsuleEl?.classList.toggle("is-collapsed", collapsed);
  if (foldBtn) {
    const label = collapsed ? (zh ? "展开智能体列表" : "Expand agent list") : (zh ? "收起智能体列表" : "Collapse agent list");
    foldBtn.title = label;
    foldBtn.setAttribute("aria-label", label);
    foldBtn.setAttribute("aria-expanded", String(!collapsed));
  }

  const nextHeight = computeDockWindowHeight(items.length, collapsed);
  if (nextHeight !== lastHeight) {
    lastHeight = nextHeight;
    resizeQueue = resizeQueue
      .then(() => dockResize(nextHeight))
      .catch(() => {
        if (lastHeight === nextHeight) lastHeight = 0;
      });
  }
}

function toggleCollapsed(): void {
  collapsed = !collapsed;
  try {
    localStorage.setItem(COLLAPSED_KEY, collapsed ? "1" : "0");
  } catch {
    /* folding still works if storage is unavailable */
  }
  paint();
  if (collapsed) scrollActiveIntoView(true);
  if (capsuleEl && agentsEl) {
    capsuleEl.classList.remove("is-changing");
    void agentsEl.offsetWidth;
    capsuleEl.classList.add("is-changing");
  }
}

function scrollActiveIntoView(instant = false): void {
  if (!agentsEl || !collapsed || !askOpen || !activeAskRuntime) return;
  const activeBtn = agentsEl.querySelector<HTMLButtonElement>(
    `.dock-agent-btn[data-runtime="${CSS.escape(activeAskRuntime)}"]`,
  );
  activeBtn?.scrollIntoView({ block: "nearest", behavior: instant ? "instant" : "smooth" });
}

function syncActiveIndicator(scroll = false): void {
  if (!agentsEl) return;
  for (const btn of agentsEl.querySelectorAll<HTMLButtonElement>(".dock-agent-btn")) {
    const id = btn.dataset.runtime;
    btn.classList.toggle("is-chat-active", Boolean(askOpen && activeAskRuntime && id === activeAskRuntime));
  }
  if (scroll) scrollActiveIntoView();
}

let companion: DockCompanionState | null = null;
let companionVersion = 0;
let pendingOpens = 0;

function applyCompanionState(state: DockCompanionState): void {
  const runtimeChanged = (companion?.activeRuntime ?? null) !== state.activeRuntime;
  const opened = state.askVisible && !companion?.askVisible;
  const repaint = runtimeChanged || activeAskRuntime !== state.activeRuntime;
  companion = state;
  activeAskRuntime = state.activeRuntime;
  askOpen = state.askVisible;
  if (repaint) paint();
  syncActiveIndicator(askOpen && (opened || runtimeChanged));

  if (toolboxBtn) {
    const toolsOpen = state.mainVisible;
    toolboxBtn.classList.toggle("is-active", toolsOpen);
    toolboxBtn.setAttribute("aria-pressed", toolsOpen ? "true" : "false");
    const label = state.mainVisible
      ? (isZh() ? "主面板已打开" : "Main panel open")
      : (isZh() ? "展开工具箱" : "Open toolbox");
    toolboxBtn.title = label;
    toolboxBtn.setAttribute("aria-label", label);
  }
  if (opened || (runtimeChanged && state.activeRuntime)) void refreshContextUsage();
}

async function fetchCompanionState(): Promise<void> {
  const version = ++companionVersion;
  try {
    const state = await dockCompanionState();
    // A newer event or click supersedes an in-flight read.
    if (version === companionVersion && !(pendingOpens > 0 && !state.askVisible)) {
      applyCompanionState(state);
    }
  } catch {
    /* ignore transient IPC failure */
  }
}

async function refreshContextUsage(): Promise<void> {
  try {
    const raw = await listChatStore();
    if (!raw) return;
    const parsed = JSON.parse(raw) as { activeId?: string; sessions?: Array<{ id?: string; runtime?: string; archived?: boolean; updatedAt?: number }> };
    const sessions = Array.isArray(parsed.sessions) ? parsed.sessions : [];
    const latestByRuntime = new Map<string, { id: string; updatedAt: number; isActive: boolean }>();
    const nextLastUsed: Record<string, number> = {};
    for (const s of sessions) {
      if (!s?.id || !s.runtime || s.archived) continue;
      const isActive = s.id === parsed.activeId;
      const updatedAt = typeof s.updatedAt === "number" ? s.updatedAt : 0;
      if (updatedAt > (nextLastUsed[s.runtime] ?? 0)) {
        nextLastUsed[s.runtime] = updatedAt;
      }
      const prev = latestByRuntime.get(s.runtime);
      if (!prev || isActive || (!prev.isActive && updatedAt > prev.updatedAt)) {
        latestByRuntime.set(s.runtime, { id: s.id, updatedAt, isActive });
      }
    }
    const next: Record<string, number> = {};
    await Promise.all(
      [...latestByRuntime.entries()].map(async ([runtime, meta]) => {
        try {
          const sRaw = await loadChatSession(meta.id);
          if (!sRaw) return;
          const session = JSON.parse(sRaw) as {
            messages?: Array<{ role?: string; text?: string }>;
          };
          const hasTurns = (session.messages ?? []).some(
            (m) => m.role === "user" || m.role === "assistant",
          );
          next[runtime] = hasTurns
            ? contextUsagePercent(session as Parameters<typeof contextUsagePercent>[0], "", undefined)
            : 0;
        } catch {
          next[runtime] = 0;
        }
      }),
    );
    const ctxChanged = Object.entries(next).some(([k, v]) => contextByRuntime[k] !== v);
    const usedChanged = Object.entries(nextLastUsed).some(([k, v]) => lastUsedByRuntime[k] !== v);
    if (ctxChanged || usedChanged) {
      contextByRuntime = { ...contextByRuntime, ...next };
      lastUsedByRuntime = { ...lastUsedByRuntime, ...nextLastUsed };
      paint();
    }
  } catch {
    // Ignore store read failures while chat DB initializes.
  }
}

async function boot(): Promise<void> {
  bindDockDrag(gripEl, isZh, toggleCollapsed, capsuleEl);
  void refreshContextUsage();
  foldBtn?.addEventListener("click", toggleCollapsed);

  void bindDockFileDrop({
    capsuleEl,
    agentsEl,
    getActiveRuntime: () => activeAskRuntime,
    onDrop: async (runtime, paths) => {
      if (runtime) {
        companionVersion++;
        pendingOpens++;
        activeAskRuntime = runtime;
        askOpen = true;
        syncActiveIndicator();
      }
      try {
        await dockDropFiles(runtime, paths);
      } catch {
        /* ignore transient drop IPC failure */
      } finally {
        if (runtime) pendingOpens--;
        void fetchCompanionState();
      }
    },
  });

  preflight.startAutoCheck();
  window.addEventListener("pagehide", () => preflight.stopAutoCheck());
  window.addEventListener("pageshow", (event) => {
    if (event.persisted) preflight.startAutoCheck();
  });
  import.meta.hot?.dispose(() => preflight.stopAutoCheck());
  toolboxBtn?.addEventListener("click", (event) => {
    if (event.detail > 0) toolboxBtn.blur();
    void dockToggleMain()
      .then(() => fetchCompanionState())
      .catch(() => {});
  });

  window.addEventListener("focus", () => {
    void fetchCompanionState();
  });

  void subscribeTaskRuns((snapshot) => {
    currentRuns = snapshot.runs;
    paint();
  });

  void listen<{ runtime?: string; pct?: number }>("dock-context-usage", (event) => {
    const rt = event.payload?.runtime;
    const pct = event.payload?.pct;
    if (!rt || typeof pct !== "number") return;
    if (contextByRuntime[rt] === pct) return;
    contextByRuntime = { ...contextByRuntime, [rt]: pct };
    if (pct > 0) {
      lastUsedByRuntime = { ...lastUsedByRuntime, [rt]: Math.max(lastUsedByRuntime[rt] ?? 0, Date.now()) };
    }
    paint();
  });
  void listen<DockCompanionState>("dock-companion-state", (event) => {
    companionVersion++;
    // Rust records the runtime before showing Ask. Keep the clicked icon
    // highlighted until the opening request finishes and confirms the state.
    if (pendingOpens > 0 && !event.payload.askVisible) return;
    applyCompanionState(event.payload);
  })
    .catch(() => {})
    .then(() => fetchCompanionState());
  void listen<DoctorReport>("doctor-report", (event) => {
    if (event.payload) {
      currentReport = event.payload;
      paint();
    }
  }).catch(() => {});

  // Paint immediately with catalog/fallback, then hydrate with live doctor scan.
  try {
    currentCatalog = await fetchRuntimeCatalog();
  } catch {
    currentCatalog = [];
  }
  paint();
  scrollActiveIntoView(true);

  try {
    currentReport = await runDoctor();
    paint();
  } catch {
    /* keep catalog fallback if doctor probe fails */
  }
}

void boot();
