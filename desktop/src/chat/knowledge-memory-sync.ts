import { getLocale } from "../i18n";
import {
  applyAgentMemorySync,
  compareAgentMemory,
  previewAgentMemorySync,
  type AgentMemoryCompareReport,
  type AgentMemorySyncPreview,
  type AgentMemorySyncResult,
  type MemoryCompareEntry,
  type MemorySyncItem,
} from "../ipc";
import {
  buildSyncRequest,
  defaultSourceRuntimeForEntry,
  defaultTargetRuntimesForSelection,
  filterMemoryEntries,
  formatStatusLabel,
  type MemoryFilter,
} from "./knowledge-memory-sync-model";
import { renderPreviewPanel, renderResultBanner } from "./knowledge-memory-sync-preview";

type MountState = {
  workspaceName: string | null;
  report: AgentMemoryCompareReport | null;
  loading: boolean;
  error: string | null;
  filter: MemoryFilter;
  selected: Map<string, string>;
  targetRuntimes: Set<string>;
  preview: AgentMemorySyncPreview | null;
  previewBusy: boolean;
  applyBusy: boolean;
  result: AgentMemorySyncResult | null;
  noticeError: string | null;
};

let activeMountToken = 0;

function h<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className?: string,
  text?: string,
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

export function mountMemorySync(host: HTMLElement, workspaceName: string | null): void {
  const token = ++activeMountToken;
  const state: MountState = {
    workspaceName,
    report: null,
    loading: true,
    error: null,
    filter: "all",
    selected: new Map(),
    targetRuntimes: new Set(),
    preview: null,
    previewBusy: false,
    applyBusy: false,
    result: null,
    noticeError: null,
  };

  const render = (): void => {
    if (token !== activeMountToken) return;
    host.replaceChildren();
    const zh = getLocale() !== "en";
    const wrap = h("div", "kb-mem-sync");

    if (state.loading && !state.report) {
      wrap.append(h("p", "chat-knowledge-empty", zh ? "正在扫描各 Agent 记忆文件…" : "Scanning agent memory files…"));
      host.append(wrap);
      return;
    }

    if (state.error) {
      wrap.append(h("p", "kb-mem-banner is-error", state.error));
      host.append(wrap);
      return;
    }

    const report = state.report;
    if (!report || !report.runtimes.length) {
      wrap.append(
        h(
          "p",
          "chat-knowledge-empty",
          zh ? "还没有注册项目，无法对照跨 Agent 记忆。" : "No project registered yet.",
        ),
      );
      host.append(wrap);
      return;
    }

    wrap.append(renderSummaryBar(report, state, zh, reload, render));

    if (state.result) {
      wrap.append(renderResultBanner(state.result, zh, () => {
        state.result = null;
        render();
      }));
    }
    if (state.noticeError) {
      wrap.append(h("p", "kb-mem-banner is-error", state.noticeError));
    }
    if (state.preview) {
      wrap.append(renderPreviewPanel(state.preview, state.applyBusy, zh, confirmSync, () => {
        state.preview = null;
        render();
      }));
    }

    wrap.append(renderToolbar(report, state, zh, triggerPreview, render));

    const visible = filterMemoryEntries(report.entries, state.filter);
    if (!visible.length) {
      wrap.append(
        h(
          "p",
          "chat-knowledge-empty",
          report.entries.length === 0
            ? zh
              ? "当前项目的各 Agent 记忆文件还是空的。"
              : "No agent memory entries found for this project."
            : zh
              ? "当前筛选条件下没有记忆条目。"
              : "No memory entries match this filter.",
        ),
      );
    } else {
      const list = h("div", "kb-mem-list");
      for (const entry of visible) {
        list.append(renderEntryCard(report, entry, state, zh, quickSyncEntry, render));
      }
      wrap.append(list);
    }

    host.append(wrap);
  };

  const reload = async (): Promise<void> => {
    state.loading = true;
    state.error = null;
    render();
    try {
      const next = await compareAgentMemory({ workspaceName: state.workspaceName });
      if (token !== activeMountToken) return;
      state.report = next;
      state.loading = false;
      const validIds = new Set(next.entries.map((e) => e.id));
      for (const key of [...state.selected.keys()]) {
        if (!validIds.has(key)) state.selected.delete(key);
      }
    } catch (err) {
      if (token !== activeMountToken) return;
      state.loading = false;
      state.error =
        err instanceof Error
          ? err.message
          : getLocale() !== "en"
            ? "读取跨 Agent 记忆失败，请确认在桌面 App 内打开。"
            : "Failed to compare agent memory.";
    }
    render();
  };

  const selectedItems = (): MemorySyncItem[] =>
    [...state.selected.entries()].map(([entryId, sourceRuntime]) => ({
      entryId,
      sourceRuntime,
    }));

  const triggerPreview = async (): Promise<void> => {
    const req = buildSyncRequest(state.workspaceName, selectedItems(), [...state.targetRuntimes]);
    if (!req) {
      state.noticeError =
        getLocale() !== "en"
          ? "请先勾选至少 1 条记忆和 1 个目标 Agent。"
          : "Select at least one entry and one target agent.";
      render();
      return;
    }
    state.noticeError = null;
    state.previewBusy = true;
    render();
    try {
      const preview = await previewAgentMemorySync(req);
      if (token !== activeMountToken) return;
      state.preview = preview;
    } catch (err) {
      if (token !== activeMountToken) return;
      state.noticeError = err instanceof Error ? err.message : String(err);
    } finally {
      state.previewBusy = false;
      render();
    }
  };

  const quickSyncEntry = (entry: MemoryCompareEntry, sourceRuntime: string): void => {
    if (!state.report) return;
    state.selected.clear();
    state.selected.set(entry.id, sourceRuntime);
    const defaults = defaultTargetRuntimesForSelection(state.report, [
      { entryId: entry.id, sourceRuntime },
    ]);
    state.targetRuntimes = new Set(defaults);
    state.result = null;
    void triggerPreview();
  };

  const confirmSync = async (): Promise<void> => {
    const req = buildSyncRequest(state.workspaceName, selectedItems(), [...state.targetRuntimes]);
    if (!req) return;
    state.applyBusy = true;
    state.noticeError = null;
    render();
    try {
      const result = await applyAgentMemorySync(req);
      if (token !== activeMountToken) return;
      state.result = result;
      state.preview = null;
      state.selected.clear();
      await reload();
    } catch (err) {
      if (token !== activeMountToken) return;
      state.noticeError = err instanceof Error ? err.message : String(err);
    } finally {
      state.applyBusy = false;
      render();
    }
  };

  void reload();
}

function renderSummaryBar(
  report: AgentMemoryCompareReport,
  state: MountState,
  zh: boolean,
  reload: () => Promise<void>,
  render: () => void,
): HTMLElement {
  const box = h("section", "kb-mem-summary");

  const rtRow = h("div", "kb-mem-runtimes");
  for (const rt of report.runtimes) {
    const cls = "kb-mem-rt-chip" + (rt.available ? "" : " is-unavailable") + (rt.entryCount > 0 ? " has-entries" : "");
    const chip = h("span", cls, rt.label + " (" + rt.entryCount + ")");
    chip.title = rt.unavailableReason || rt.targetPath;
    rtRow.append(chip);
  }
  const refreshBtn = h("button", "kb-mem-btn", zh ? "刷新" : "Refresh");
  refreshBtn.type = "button";
  refreshBtn.disabled = state.loading;
  refreshBtn.addEventListener("click", () => void reload());
  rtRow.append(refreshBtn);
  box.append(rtRow);

  const filterRow = h("div", "kb-mem-filters");
  const pills: Array<{ id: MemoryFilter; label: string; count: number }> = [
    { id: "all", label: zh ? "全部" : "All", count: report.summary.total },
    { id: "diverged", label: zh ? "有差异" : "Diverged", count: report.summary.diverged },
    { id: "unique", label: zh ? "仅单端" : "Unique", count: report.summary.unique },
    { id: "shared", label: zh ? "共用" : "Shared", count: report.summary.shared },
  ];
  for (const pill of pills) {
    const btn = h(
      "button",
      "kb-mem-filter" + (state.filter === pill.id ? " is-on" : ""),
      pill.label + " " + pill.count,
    );
    btn.type = "button";
    btn.setAttribute("aria-pressed", state.filter === pill.id ? "true" : "false");
    btn.addEventListener("click", () => {
      state.filter = pill.id;
      render();
    });
    filterRow.append(btn);
  }
  box.append(filterRow);
  return box;
}

function renderToolbar(
  report: AgentMemoryCompareReport,
  state: MountState,
  zh: boolean,
  triggerPreview: () => Promise<void>,
  render: () => void,
): HTMLElement {
  const bar = h("div", "kb-mem-toolbar");
  const info = h(
    "span",
    "kb-mem-toolbar-info",
    zh
      ? "已选 " + state.selected.size + " 条 · 同步目标："
      : state.selected.size + " selected · Sync targets:",
  );
  bar.append(info);

  const targetsWrap = h("div", "kb-mem-targets");
  for (const rt of report.runtimes) {
    if (!rt.available) continue;
    const label = h("label", "kb-mem-target-opt");
    const cb = document.createElement("input");
    cb.type = "checkbox";
    cb.checked = state.targetRuntimes.has(rt.runtime);
    cb.addEventListener("change", () => {
      if (cb.checked) state.targetRuntimes.add(rt.runtime);
      else state.targetRuntimes.delete(rt.runtime);
      state.preview = null;
      render();
    });
    label.append(cb, document.createTextNode(rt.label));
    targetsWrap.append(label);
  }
  bar.append(targetsWrap);

  const actions = h("div", "kb-mem-toolbar-actions");
  const previewBtn = h(
    "button",
    "kb-mem-btn is-primary",
    state.previewBusy ? (zh ? "生成预览中…" : "Previewing…") : zh ? "预览同步" : "Preview Sync",
  );
  previewBtn.type = "button";
  previewBtn.disabled = state.selected.size === 0 || state.targetRuntimes.size === 0 || state.previewBusy;
  previewBtn.addEventListener("click", () => void triggerPreview());
  actions.append(previewBtn);

  if (state.selected.size > 0) {
    const clearBtn = h("button", "kb-mem-btn", zh ? "清空" : "Clear");
    clearBtn.type = "button";
    clearBtn.addEventListener("click", () => {
      state.selected.clear();
      state.preview = null;
      render();
    });
    actions.append(clearBtn);
  }
  bar.append(actions);
  return bar;
}

function renderEntryCard(
  report: AgentMemoryCompareReport,
  entry: MemoryCompareEntry,
  state: MountState,
  zh: boolean,
  quickSyncEntry: (entry: MemoryCompareEntry, sourceRuntime: string) => void,
  render: () => void,
): HTMLElement {
  const card = h("article", "kb-mem-card is-" + entry.status);
  const head = h("div", "kb-mem-card-head");

  const left = h("div", "kb-mem-card-left");
  const cb = document.createElement("input");
  cb.type = "checkbox";
  cb.checked = state.selected.has(entry.id);
  const currentSource = state.selected.get(entry.id) ?? defaultSourceRuntimeForEntry(entry);
  cb.addEventListener("change", () => {
    if (cb.checked) {
      state.selected.set(entry.id, currentSource);
      if (state.targetRuntimes.size === 0) {
        const defaults = defaultTargetRuntimesForSelection(report, [
          { entryId: entry.id, sourceRuntime: currentSource },
        ]);
        for (const rt of defaults) state.targetRuntimes.add(rt);
      }
    } else {
      state.selected.delete(entry.id);
    }
    state.preview = null;
    render();
  });
  left.append(cb);
  left.append(h("strong", "kb-mem-card-title", entry.heading));
  left.append(h("span", "kb-mem-badge is-" + entry.status, formatStatusLabel(entry.status, zh)));
  head.append(left);

  const right = h("div", "kb-mem-card-right");
  let pickedSource = currentSource;
  if (entry.occurrences.length > 1 && entry.status === "diverged") {
    const sel = document.createElement("select");
    sel.className = "kb-mem-select";
    for (const occ of entry.occurrences) {
      const opt = document.createElement("option");
      opt.value = occ.runtime;
      opt.textContent = zh ? "以 " + occ.runtimeLabel + " 为准" : "Source: " + occ.runtimeLabel;
      opt.selected = occ.runtime === pickedSource;
      sel.append(opt);
    }
    sel.addEventListener("change", () => {
      pickedSource = sel.value;
      if (state.selected.has(entry.id)) {
        state.selected.set(entry.id, pickedSource);
        state.preview = null;
        render();
      }
    });
    right.append(sel);
  }

  if (entry.missingIn.length > 0 || entry.status === "diverged") {
    const syncBtn = h("button", "kb-mem-btn", zh ? "同步到其他 Agent" : "Sync to others");
    syncBtn.type = "button";
    syncBtn.addEventListener("click", () => quickSyncEntry(entry, pickedSource));
    right.append(syncBtn);
  }
  head.append(right);
  card.append(head);

  const rtLabels = new Map(report.runtimes.map((r) => [r.runtime, r.label]));
  const meta = h("div", "kb-mem-card-meta");
  const presentText = entry.presentIn.map((id) => rtLabels.get(id) ?? id).join(" · ");
  meta.append(h("span", "kb-mem-meta-present", (zh ? "已有: " : "In: ") + presentText));
  if (entry.missingIn.length > 0) {
    const missingText = entry.missingIn.map((id) => rtLabels.get(id) ?? id).join(" · ");
    meta.append(h("span", "kb-mem-meta-missing", (zh ? "缺少: " : "Missing: ") + missingText));
  }
  card.append(meta);

  if (entry.status === "diverged") {
    const grid = h("div", "kb-mem-diff-grid");
    for (const occ of entry.occurrences) {
      const col = h("div", "kb-mem-diff-col");
      col.append(h("div", "kb-mem-diff-col-head", occ.runtimeLabel + " · " + occ.sourceLabel));
      col.append(h("pre", "kb-mem-code", occ.rawText));
      grid.append(col);
    }
    card.append(grid);
  } else if (entry.occurrences[0]) {
    card.append(h("pre", "kb-mem-code", entry.occurrences[0].rawText));
  }

  return card;
}

