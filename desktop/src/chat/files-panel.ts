import { convertFileSrc } from "@tauri-apps/api/core";
import { escapeHtml, renderMarkdown } from "../markdown";
import { t } from "../i18n";
import { highlightCode } from "./code-highlight";
import {
  findWorkspacePath,
  type WorkspaceDirEntry,
  type WorkspaceSheet,
} from "../ipc";
import { listDirForPanel, readFileForPanel, writeFileForPanel } from "./files-panel-io";
import { fileChangeFor, hasFileChange, type FileChangePreview } from "./file-changes";
import { inlineFileDiff, type DiffLine } from "./file-diff";
import { pageAddress, wrapHtmlForPreview, type UiStep, type UiStepKind } from "./page-preview";
import { syncChatFilesSplitter } from "./layout-resize";
import { deferFilesPanelHide, preparePanelSlide, syncPanelSlide } from "./panel-slide";
import {
  closeOpenTab,
  parentFolder,
  rememberOpenTab,
  tabKey,
  type OpenFileTab,
} from "./files-open-tabs";

export type FilesPanelDeps = {
  mainEl: HTMLElement;
  toggleEl: HTMLButtonElement;
  panelEl: HTMLElement;
  listEl: HTMLElement;
  viewEl: HTMLElement;
  closeEl: HTMLButtonElement;
  layoutEl: HTMLButtonElement;
  treeEl: HTMLButtonElement;
  breadcrumbEl: HTMLElement;
  fileNameEl: HTMLElement;
  placeholderEl: HTMLElement;
  previewEl: HTMLPreElement;
  editorEl: HTMLTextAreaElement;
  codeEl: HTMLElement;
  imageEl: HTMLElement;
  sheetEl: HTMLElement;
  noticeEl: HTMLElement;
  emptyEl: HTMLElement;
  getRoot: () => string;
  /** When set, file ops go through the linked computer instead of this one. */
  getHostId?: () => string | null;
  setStatus: (text: string, tone?: "ok" | "warn" | "error" | "muted") => void;
};

type PanelMode = "closed" | "list" | "file";
type FilesLayout = "cover" | "split";
const LAYOUT_KEY = "agent-doctor-ask-files-layout";
const TREE_KEY = "agent-doctor-ask-files-tree";

function readFilesLayout(): FilesLayout {
  return localStorage.getItem(LAYOUT_KEY) === "split" ? "split" : "cover";
}

export function createFilesPanel(deps: FilesPanelDeps) {
  let mode: PanelMode = "closed";
  let layout: FilesLayout = readFilesLayout();
  let treeCollapsed = localStorage.getItem(TREE_KEY) === "hidden";
  let listRelative = "";
  let listedRoot = "";
  let listedHost = "";
  let listGeneration = 0;
  let openFileRelative = "";
  let openFileLanguage = "text";
  let dirty = false;
  let saveTimer = 0;
  const diffEl = deps.panelEl.querySelector<HTMLElement>("#chat-files-diff");
  const modeEl = deps.panelEl.querySelector<HTMLElement>("#chat-files-mode");
  const modePreviewEl = deps.panelEl.querySelector<HTMLButtonElement>("#chat-files-mode-preview");
  const modeSourceEl = deps.panelEl.querySelector<HTMLButtonElement>("#chat-files-mode-source");
  const renderedEl = deps.panelEl.querySelector<HTMLElement>("#chat-files-rendered");
  const renderedDocEl = deps.panelEl.querySelector<HTMLElement>(".chat-files-rendered-doc");
  const renderedFrameEl = deps.panelEl.querySelector<HTMLIFrameElement>(".chat-files-rendered-frame");
  const browserEl = deps.panelEl.querySelector<HTMLElement>("#chat-files-browser");
  const browserBackEl = deps.panelEl.querySelector<HTMLButtonElement>("#chat-files-browser-back");
  const browserForwardEl = deps.panelEl.querySelector<HTMLButtonElement>("#chat-files-browser-forward");
  const browserReloadEl = deps.panelEl.querySelector<HTMLButtonElement>("#chat-files-browser-reload");
  const browserAddressEl = deps.panelEl.querySelector<HTMLInputElement>("#chat-files-browser-address");
  const uiEl = deps.panelEl.querySelector<HTMLElement>("#chat-files-ui");
  const uiStepsEl = deps.panelEl.querySelector<HTMLElement>("#chat-files-ui-steps");
  const uiAddEl = deps.panelEl.querySelector<HTMLButtonElement>("#chat-files-ui-add");
  const uiRunEl = deps.panelEl.querySelector<HTMLButtonElement>("#chat-files-ui-run");
  const browserChecksEl = deps.panelEl.querySelector<HTMLElement>("#chat-files-browser-checks");
  let previewOn = false;
  let pageHtml = "";
  let pageStops: Array<{ kind: "file" } | { kind: "url"; url: string }> = [];
  let pageAt = -1;
  let uiSteps: UiStep[] = [{ kind: "click", target: "", text: "" }];
  let uiRunning = false;
  let uiResultWait = 0;
  let uiResultHandler: ((event: MessageEvent) => void) | null = null;
  /** Folder of a file opened from outside the project, such as /tmp. */
  let outsideRoot: string | null = null;
  let openTabs: OpenFileTab[] = [];
  const titleEl = deps.fileNameEl.parentElement;
  const viewHeadEl = titleEl?.parentElement ?? null;
  const tabsEl = document.createElement("div");
  tabsEl.className = "chat-files-tabs";
  tabsEl.setAttribute("role", "tablist");
  tabsEl.addEventListener("wheel", (event) => {
    if (tabsEl.scrollWidth <= tabsEl.clientWidth) return;
    if (Math.abs(event.deltaY) > Math.abs(event.deltaX)) {
      event.preventDefault();
      tabsEl.scrollLeft += event.deltaY;
    }
  }, { passive: false });
  titleEl?.before(tabsEl);

  function rootOrWarn(): string | null {
    if (outsideRoot) return outsideRoot;
    const root = deps.getRoot().trim();
    if (!root || root === "—") {
      deps.setStatus(t("chat.filesNoFolder"), "warn");
      return null;
    }
    return root;
  }

  function syncLayoutButton(): void {
    const split = layout === "split";
    const label = t(split ? "chat.filesCover" : "chat.filesSplit");
    const hint = t(split ? "chat.filesCoverHint" : "chat.filesSplitHint");
    deps.layoutEl.title = hint;
    deps.layoutEl.setAttribute("aria-label", label);
    deps.layoutEl.setAttribute("aria-pressed", split ? "true" : "false");
    deps.layoutEl.classList.toggle("is-on", split);
    deps.layoutEl.querySelector<SVGElement>(".chat-files-layout-icon-split")?.toggleAttribute("hidden", split);
    deps.layoutEl.querySelector<SVGElement>(".chat-files-layout-icon-cover")?.toggleAttribute("hidden", !split);
  }

  function syncTreeButton(): void {
    if (deps.panelEl.classList.contains("is-tree-collapsed") !== treeCollapsed) preparePanelSlide();
    deps.panelEl.classList.toggle("is-tree-collapsed", treeCollapsed);
    const label = t(treeCollapsed ? "chat.filesTreeShow" : "chat.filesTreeHide");
    const hint = t(treeCollapsed ? "chat.filesTreeShowHint" : "chat.filesTreeHideHint");
    deps.treeEl.title = hint;
    deps.treeEl.setAttribute("aria-label", label);
    deps.treeEl.setAttribute("aria-pressed", treeCollapsed ? "true" : "false");
    const pick = deps.placeholderEl.querySelector<HTMLElement>("[data-i18n='chat.filesPickOne']");
    if (pick) pick.textContent = t(treeCollapsed ? "chat.filesPickOneFolded" : "chat.filesPickOne");
  }

  function rememberTree(collapsed: boolean): void {
    treeCollapsed = collapsed;
    localStorage.setItem(TREE_KEY, collapsed ? "hidden" : "shown");
  }

  function currentRootKey(): string {
    return outsideRoot ?? deps.getRoot().trim();
  }

  function paintTabs(): void {
    const active = tabKey(currentRootKey(), openFileRelative);
    const hasTabs = openTabs.length > 0;
    viewHeadEl?.classList.toggle("has-tabs", hasTabs);
    if (titleEl) titleEl.hidden = hasTabs;
    tabsEl.replaceChildren();
    let activeEl: HTMLElement | null = null;
    for (const tab of openTabs) {
      const isOn = tab.key === active;
      const item = document.createElement("div");
      item.className = `chat-files-tab${isOn ? " is-on" : ""}`;
      if (isOn) activeEl = item;
      item.setAttribute("role", "tab");
      item.setAttribute("aria-selected", tab.key === active ? "true" : "false");
      const open = document.createElement("button");
      open.type = "button";
      open.className = "chat-files-tab-open";
      open.textContent = tab.name;
      open.title = tab.relative;
      open.addEventListener("click", () => activateTab(tab));
      const close = document.createElement("button");
      close.type = "button";
      close.className = "chat-files-tab-x";
      close.textContent = "×";
      close.title = t("chat.filesTabClose");
      close.setAttribute("aria-label", t("chat.filesTabClose"));
      close.addEventListener("click", (event) => {
        event.stopPropagation();
        dismissTab(tab.key);
      });
      item.append(open, close);
      tabsEl.append(item);
    }
    activeEl?.scrollIntoView?.({ block: "nearest", inline: "nearest" });
  }

  function noteOpenTab(name: string, relative: string): void {
    const root = currentRootKey();
    openTabs = rememberOpenTab(openTabs, {
      key: tabKey(root, relative),
      name,
      relative,
      root,
      external: Boolean(outsideRoot),
    });
    paintTabs();
  }

  function clearOpenFile(): void {
    openFileRelative = "";
    dirty = false;
    deps.viewEl.hidden = false;
    deps.placeholderEl.hidden = false;
    deps.fileNameEl.hidden = false;
    deps.fileNameEl.textContent = t("chat.filesPreviewTitle");
    deps.codeEl.hidden = true;
    deps.imageEl.hidden = true;
    deps.sheetEl.hidden = true;
    if (renderedEl) renderedEl.hidden = true;
    syncPreviewMode();
  }

  function activateTab(tab: OpenFileTab): void {
    outsideRoot = tab.external ? tab.root : null;
    rememberTree(false);
    syncTreeButton();
    void openFile(tab.relative);
  }

  function dismissTab(key: string): void {
    const active = tabKey(currentRootKey(), openFileRelative);
    const result = closeOpenTab(openTabs, key);
    openTabs = result.tabs;
    paintTabs();
    if (key !== active) return;
    if (!result.next) {
      clearOpenFile();
      showList();
      return;
    }
    activateTab(result.next);
  }

  function markActiveFile(): void {
    deps.listEl.querySelectorAll<HTMLElement>(".chat-files-item").forEach((item) => {
      const on = !item.classList.contains("is-dir") && item.dataset.path === openFileRelative;
      item.classList.toggle("is-active", on);
    });
  }

  /** The folder list on the right shows the files next to the one that is open. */
  function ensureFolderListed(relative: string): void {
    const folder = parentFolder(relative);
    const root = currentRootKey();
    const missing = deps.listEl.querySelector(".chat-files-item") == null;
    if (folder !== listRelative || root !== listedRoot || missing) {
      listRelative = folder;
      showList();
      return;
    }
    markActiveFile();
  }

  function setOpen(open: boolean): void {
    preparePanelSlide();
    mode = open ? "list" : "closed";
    deps.mainEl.classList.toggle("is-files-open", open);
    deps.mainEl.classList.toggle("is-files-split", open && layout === "split");
    deps.toggleEl.classList.toggle("is-on", open);
    deps.toggleEl.setAttribute("aria-pressed", open ? "true" : "false");
    deps.panelEl.hidden = !open && !deferFilesPanelHide();
    deps.panelEl.setAttribute("aria-hidden", open ? "false" : "true");
    syncChatFilesSplitter(open && layout === "split");
    syncLayoutButton();
    syncTreeButton();
    syncPanelSlide();
  }

  function paintInlineRows(rows: DiffLine[]): void {
    const code = deps.previewEl.querySelector("code");
    if (!code) return;
    code.className = "";
    code.replaceChildren();
    let firstChange = -1;
    rows.forEach((row, index) => {
      const line = document.createElement("div");
      line.className = "chat-files-inline";
      line.dataset.kind = row.kind;
      line.textContent = row.text.length ? row.text : " ";
      code.append(line);
      if (firstChange < 0 && row.kind !== "same") firstChange = index;
    });
    if (firstChange > 2) {
      const lineHeight = parseFloat(getComputedStyle(deps.previewEl).lineHeight) || 22;
      deps.previewEl.scrollTop = Math.max(0, (firstChange - 2) * lineHeight);
    }
  }

  function canPreview(language: string): boolean {
    return language === "markdown" || language === "html";
  }

  function syncPreviewMode(): void {
    const show = canPreview(openFileLanguage) && !deps.viewEl.hidden && deps.placeholderEl.hidden;
    if (modeEl) modeEl.hidden = !show;
    modePreviewEl?.classList.toggle("is-on", previewOn);
    modeSourceEl?.classList.toggle("is-on", !previewOn);
    modePreviewEl?.setAttribute("aria-pressed", previewOn ? "true" : "false");
    modeSourceEl?.setAttribute("aria-pressed", previewOn ? "false" : "true");
    if (!show || !previewOn) {
      if (renderedEl) renderedEl.hidden = true;
      if (browserEl) browserEl.hidden = true;
      if (uiEl) uiEl.hidden = true;
      if (browserChecksEl) browserChecksEl.hidden = true;
      renderedFrameEl?.removeAttribute("srcdoc");
    }
  }

  function paintPageChecks(lines: Array<{ ok: boolean; text: string }> | null): void {
    if (!browserChecksEl) return;
    browserChecksEl.replaceChildren();
    if (!lines || lines.length === 0) {
      browserChecksEl.hidden = true;
      return;
    }
    browserChecksEl.hidden = false;
    for (const line of lines) {
      const item = document.createElement("li");
      item.dataset.ok = line.ok ? "1" : "0";
      item.textContent = line.text;
      browserChecksEl.append(item);
    }
  }

  function stepResultText(code: string, name: string): { ok: boolean; text: string } {
    const named = { name };
    if (code === "clicked") return { ok: true, text: t("chat.uiClicked", named) };
    if (code === "missing") return { ok: false, text: t("chat.uiMissing", named) };
    if (code === "filled") return { ok: true, text: t("chat.uiFilled", named) };
    if (code === "nofield") return { ok: false, text: t("chat.uiNoField", named) };
    if (code === "seen") return { ok: true, text: t("chat.uiSeen", named) };
    if (code === "unseen") return { ok: false, text: t("chat.uiUnseen", named) };
    return { ok: false, text: t("chat.uiFailed") };
  }

  function readUiStepsFromDom(): void {
    if (!uiStepsEl) return;
    const next: UiStep[] = [];
    uiStepsEl.querySelectorAll<HTMLElement>(".chat-files-ui-step").forEach((row) => {
      const kind = (row.querySelector("select")?.value || "click") as UiStepKind;
      const target = row.querySelector<HTMLInputElement>("[data-field='target']")?.value ?? "";
      const text = row.querySelector<HTMLInputElement>("[data-field='text']")?.value ?? "";
      next.push({ kind, target, text });
    });
    if (next.length) uiSteps = next;
  }

  function paintUiSteps(): void {
    if (!uiStepsEl) return;
    uiStepsEl.replaceChildren();
    if (uiSteps.length === 0) uiSteps = [{ kind: "click", target: "", text: "" }];
    for (const step of uiSteps) {
      const row = document.createElement("div");
      row.className = "chat-files-ui-step";
      const kind = document.createElement("select");
      kind.className = "chat-files-ui-kind";
      for (const optionKind of ["click", "fill", "see"] as const) {
        const option = document.createElement("option");
        option.value = optionKind;
        option.textContent = t(
          optionKind === "click" ? "chat.uiClick" : optionKind === "fill" ? "chat.uiFill" : "chat.uiSee",
        );
        if (optionKind === step.kind) option.selected = true;
        kind.append(option);
      }
      const target = document.createElement("input");
      target.className = "chat-files-ui-input";
      target.dataset.field = "target";
      target.value = step.target;
      const text = document.createElement("input");
      text.className = "chat-files-ui-input";
      text.dataset.field = "text";
      text.value = step.text;
      const remove = document.createElement("button");
      remove.type = "button";
      remove.className = "chat-files-ui-remove";
      remove.textContent = "×";
      remove.setAttribute("aria-label", t("chat.uiRemove"));
      const syncFields = () => {
        const current = kind.value as UiStepKind;
        text.hidden = current !== "fill";
        target.placeholder = t(
          current === "click" ? "chat.uiClickHint" : current === "fill" ? "chat.uiFieldHint" : "chat.uiSeeHint",
        );
        text.placeholder = t("chat.uiTextHint");
      };
      kind.addEventListener("change", () => {
        syncFields();
        readUiStepsFromDom();
      });
      target.addEventListener("input", () => readUiStepsFromDom());
      text.addEventListener("input", () => readUiStepsFromDom());
      remove.addEventListener("click", () => {
        readUiStepsFromDom();
        const index = Array.prototype.indexOf.call(uiStepsEl.children, row);
        uiSteps.splice(index, 1);
        paintUiSteps();
      });
      syncFields();
      row.append(kind, target, text, remove);
      uiStepsEl.append(row);
    }
  }

  function syncBrowserButtons(): void {
    if (browserBackEl) browserBackEl.disabled = pageAt <= 0;
    if (browserForwardEl) browserForwardEl.disabled = pageAt < 0 || pageAt >= pageStops.length - 1;
    const stop = pageStops[pageAt];
    const onUrl = stop?.kind === "url";
    if (browserAddressEl) {
      browserAddressEl.hidden = !onUrl;
      if (onUrl && document.activeElement !== browserAddressEl) browserAddressEl.value = stop.url;
    }
    deps.fileNameEl.hidden = onUrl;
  }

  function loadPageStop(): void {
    if (!renderedFrameEl) return;
    const stop = pageStops[pageAt];
    paintPageChecks(null);
    window.clearTimeout(uiResultWait);
    if (!stop) return;
    if (stop.kind === "file") {
      renderedFrameEl.removeAttribute("src");
      renderedFrameEl.srcdoc = wrapHtmlForPreview(pageHtml);
    } else {
      renderedFrameEl.removeAttribute("srcdoc");
      renderedFrameEl.src = stop.url;
    }
    syncBrowserButtons();
  }

  function openHtmlPage(content: string): void {
    pageHtml = content;
    pageStops = [{ kind: "file" }];
    pageAt = 0;
    if (browserEl) browserEl.hidden = false;
    if (uiEl) uiEl.hidden = true;
    loadPageStop();
  }

  function askPageStep(step: UiStep, id: number): Promise<{ ok: boolean; code: string; target: string }> {
    const frame = renderedFrameEl?.contentWindow;
    if (!frame) return Promise.resolve({ ok: false, code: "failed", target: step.target });
    return new Promise((resolve) => {
      const finish = (code: string, ok: boolean) => {
        window.clearTimeout(uiResultWait);
        if (uiResultHandler) window.removeEventListener("message", uiResultHandler);
        uiResultHandler = null;
        resolve({ ok, code, target: step.target });
      };
      uiResultHandler = (event: MessageEvent) => {
        const data = event.data as { source?: string; id?: number; ok?: boolean; code?: string; target?: string } | null;
        if (!data || data.source !== "agent-doctor-ui-result" || data.id !== id) return;
        if (event.source !== frame) return;
        finish(data.code || "failed", Boolean(data.ok));
      };
      window.addEventListener("message", uiResultHandler);
      uiResultWait = window.setTimeout(() => finish("failed", false), 2000);
      frame.postMessage({ source: "agent-doctor-ui", id, step }, "*");
    });
  }

  async function runUiSteps(): Promise<void> {
    if (uiRunning) return;
    readUiStepsFromDom();
    const steps = uiSteps.filter((step) => step.target.trim());
    if (steps.length === 0) {
      deps.setStatus(t("chat.uiNeedStep"), "warn");
      return;
    }
    if (pageStops[pageAt]?.kind !== "file") {
      paintPageChecks([{ ok: false, text: t("chat.uiOutside") }]);
      return;
    }
    uiRunning = true;
    if (uiRunEl) uiRunEl.disabled = true;
    const lines: Array<{ ok: boolean; text: string }> = [];
    paintPageChecks([{ ok: true, text: t("chat.browserWaiting") }]);
    for (let index = 0; index < steps.length; index += 1) {
      const result = await askPageStep(steps[index], index + 1);
      lines.push(stepResultText(result.code, result.target.trim()));
      paintPageChecks(lines);
      if (!result.ok) break;
      await new Promise((resolve) => window.setTimeout(resolve, 180));
    }
    uiRunning = false;
    if (uiRunEl) uiRunEl.disabled = false;
  }

  function showRendered(content: string): void {
    if (!renderedEl || !renderedDocEl || !renderedFrameEl) return;
    previewOn = true;
    deps.codeEl.hidden = true;
    renderedEl.hidden = false;
    const html = openFileLanguage === "html";
    renderedEl.classList.toggle("is-html", html);
    renderedDocEl.hidden = html;
    renderedFrameEl.hidden = !html;
    if (html) {
      renderedDocEl.replaceChildren();
      renderedFrameEl.hidden = false;
      openHtmlPage(content);
    } else {
      if (browserEl) browserEl.hidden = true;
      deps.fileNameEl.hidden = false;
      paintPageChecks(null);
      renderedFrameEl.removeAttribute("srcdoc");
      renderedDocEl.innerHTML = renderMarkdown(content);
    }
    syncPreviewMode();
  }

  function showSource(): void {
    previewOn = false;
    if (renderedEl) renderedEl.hidden = true;
    renderedFrameEl?.removeAttribute("srcdoc");
    if (!deps.imageEl.hidden || !deps.sheetEl.hidden || !deps.noticeEl.hidden) {
      deps.codeEl.hidden = true;
    } else if (openFileLanguage) {
      deps.codeEl.hidden = false;
    }
    syncPreviewMode();
  }

  function showEditableFile(content: string, language: string): void {
    deps.codeEl.classList.remove("is-inline-diff");
    deps.editorEl.hidden = false;
    const code = deps.previewEl.querySelector("code");
    if (code) {
      code.className = `language-${language}`;
      code.innerHTML = highlightCode(content, language);
    }
  }

  function paintFile(
    content: string,
    language: string,
    editable: boolean,
    resetScroll = false,
    change?: FileChangePreview,
  ): void {
    const top = deps.editorEl.scrollTop;
    const left = deps.editorEl.scrollLeft;
    deps.editorEl.value = content;
    deps.editorEl.className = `chat-files-editor language-${language}`;
    const rows = editable && change && !dirty
      ? inlineFileDiff(content, change.deletedLines ?? [], change.addedLines ?? [])
      : null;
    if (rows) {
      paintInlineRows(rows);
      deps.codeEl.classList.add("is-inline-diff");
      deps.editorEl.hidden = true;
      if (diffEl) diffEl.hidden = true;
    } else {
      showEditableFile(content, language);
      deps.editorEl.hidden = !editable;
    }
    if (!rows) {
      deps.editorEl.scrollTop = resetScroll ? 0 : top;
      deps.editorEl.scrollLeft = resetScroll ? 0 : left;
      deps.previewEl.scrollTop = deps.editorEl.scrollTop;
      deps.previewEl.scrollLeft = deps.editorEl.scrollLeft;
    }
    if (previewOn && canPreview(language)) showRendered(content);
    else syncPreviewMode();
  }

  function columnLabel(index: number): string {
    let label = "";
    for (let n = index + 1; n > 0; n = Math.floor((n - 1) / 26)) {
      label = String.fromCharCode(65 + ((n - 1) % 26)) + label;
    }
    return label;
  }

  function paintSheet(sheets: WorkspaceSheet[], active: number): void {
    const tabs = deps.sheetEl.querySelector<HTMLElement>(".chat-files-sheet-tabs")!;
    const table = deps.sheetEl.querySelector<HTMLTableElement>(".chat-files-sheet-table")!;
    const note = deps.sheetEl.querySelector<HTMLElement>(".chat-files-sheet-note")!;
    const scroll = deps.sheetEl.querySelector<HTMLElement>(".chat-files-sheet-scroll")!;

    tabs.replaceChildren();
    tabs.hidden = sheets.length < 2;
    sheets.forEach((sheet, index) => {
      const tab = document.createElement("button");
      tab.type = "button";
      tab.className = `chat-files-sheet-tab${index === active ? " is-active" : ""}`;
      tab.setAttribute("role", "tab");
      tab.setAttribute("aria-selected", index === active ? "true" : "false");
      tab.textContent = sheet.name;
      tab.addEventListener("click", () => paintSheet(sheets, index));
      tabs.append(tab);
    });

    const sheet = sheets[active];
    const width = sheet.rows.reduce((max, row) => Math.max(max, row.length), 0);
    table.replaceChildren();
    if (width > 0) {
      const head = table.createTHead().insertRow();
      head.append(document.createElement("th"));
      for (let col = 0; col < width; col++) {
        const th = document.createElement("th");
        th.textContent = columnLabel(col);
        head.append(th);
      }
      const body = table.createTBody();
      sheet.rows.forEach((row, rowIndex) => {
        const tr = body.insertRow();
        const th = document.createElement("th");
        th.textContent = String(rowIndex + 1);
        tr.append(th);
        for (let col = 0; col < width; col++) {
          tr.insertCell().textContent = row[col] ?? "";
        }
      });
    }
    note.hidden = width > 0 && !sheet.truncated;
    note.textContent = width === 0 ? t("chat.filesSheetEmpty") : t("chat.filesSheetTruncated");
    scroll.scrollTop = 0;
    scroll.scrollLeft = 0;
  }

  function showList(): void {
    deps.listEl.hidden = false;
    void renderList();
  }

  function breadcrumbLabel(relative: string): string {
    if (!relative) return t("chat.filesHere");
    return relative.split("/").filter(Boolean).join(" / ");
  }

  async function renderList(): Promise<void> {
    const root = rootOrWarn();
    if (!root) {
      setOpen(false);
      return;
    }
    const generation = ++listGeneration;
    deps.breadcrumbEl.textContent = breadcrumbLabel(listRelative);
    listedRoot = currentRootKey();
    listedHost = deps.getHostId?.()?.trim() || "";
    for (const item of deps.listEl.querySelectorAll(".chat-files-item, .chat-files-nest")) item.remove();
    deps.emptyEl.hidden = true;

    try {
      const entries = await listDirForPanel(deps.getHostId?.(), root, listRelative || null);
      if (generation !== listGeneration) return;
      if (listRelative) {
        const up = document.createElement("button");
        up.type = "button";
        up.className = "chat-files-item is-dir";
        up.innerHTML = `<span class="chat-files-item-icon" aria-hidden="true">↩</span><span class="chat-files-item-name">${escapeHtml(t("chat.filesUp"))}</span>`;
        up.addEventListener("click", () => {
          const parts = listRelative.split("/").filter(Boolean);
          parts.pop();
          listRelative = parts.join("/");
          showList();
        });
        deps.listEl.append(up);
      }
      if (entries.length === 0) {
        deps.emptyEl.hidden = false;
        deps.emptyEl.textContent = t("chat.filesEmpty");
        return;
      }
      for (const entry of entries) {
        deps.listEl.append(renderEntry(entry));
      }
    } catch (error) {
      deps.setStatus(String(error ?? t("chat.filesLoadFailed")), "error");
    }
  }

  function renderEntry(entry: WorkspaceDirEntry): HTMLElement {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = `chat-files-item${entry.isDir ? " is-dir" : " is-file"}`;
    btn.dataset.path = entry.relativePath;
    if (!entry.isDir && entry.relativePath === openFileRelative) {
      btn.classList.add("is-active");
    }
    const icon = entry.isDir
      ? `<svg width="16" height="16" viewBox="0 0 24 24" fill="none"><path d="M3.75 6.75A1.75 1.75 0 0 1 5.5 5h4.1l2 2.25h6.9A1.75 1.75 0 0 1 20.25 9v8A1.75 1.75 0 0 1 18.5 18.75h-13A1.75 1.75 0 0 1 3.75 17V6.75Z" stroke="currentColor" stroke-width="1.55" stroke-linejoin="round"/></svg>`
      : `<svg width="16" height="16" viewBox="0 0 24 24" fill="none"><path d="M6 3.75h7l5 5V20.25H6V3.75Z" stroke="currentColor" stroke-width="1.45" stroke-linejoin="round"/><path d="M13 3.75v5h5" stroke="currentColor" stroke-width="1.45" stroke-linejoin="round"/></svg>`;
    btn.innerHTML = `<span class="chat-files-item-icon" aria-hidden="true">${icon}</span><span class="chat-files-item-name">${escapeHtml(entry.name)}</span>${entry.isDir ? `<span class="chat-files-item-chevron" aria-hidden="true">›</span>` : ""}`;
    btn.addEventListener("click", () => {
      if (entry.isDir) {
        void toggleFolder(btn, entry.relativePath);
        return;
      }
      void openFile(entry.relativePath, btn);
    });
    return btn;
  }

  async function toggleFolder(btn: HTMLElement, relative: string): Promise<void> {
    const nested = btn.nextElementSibling;
    if (nested?.classList.contains("chat-files-nest")) {
      nested.remove();
      btn.classList.remove("is-open");
      return;
    }
    const root = rootOrWarn();
    if (!root) return;
    btn.classList.add("is-open");
    try {
      const entries = await listDirForPanel(deps.getHostId?.(), root, relative);
      if (!btn.isConnected) return;
      const nest = document.createElement("div");
      nest.className = "chat-files-nest";
      if (entries.length === 0) {
        const empty = document.createElement("p");
        empty.className = "chat-files-empty";
        empty.textContent = t("chat.filesEmpty");
        nest.append(empty);
      } else {
        for (const entry of entries) nest.append(renderEntry(entry));
      }
      btn.after(nest);
    } catch (error) {
      btn.classList.remove("is-open");
      deps.setStatus(String(error ?? t("chat.filesLoadFailed")), "error");
    }
  }

  function revealLines(content: string, start = 0, end = start): void {
    if (start < 1) return;
    const lines = content.split("\n");
    const first = Math.min(start, lines.length);
    const last = Math.min(Math.max(end || first, first), lines.length);
    let selectionStart = 0;
    for (let i = 0; i < first - 1; i++) selectionStart += lines[i].length + 1;
    let selectionEnd = selectionStart;
    for (let i = first - 1; i < last; i++) selectionEnd += lines[i].length + (i < last - 1 ? 1 : 0);
    deps.editorEl.setSelectionRange(selectionStart, selectionEnd);
    const lineHeight = parseFloat(getComputedStyle(deps.editorEl).lineHeight) || 20;
    deps.editorEl.scrollTop = Math.max(0, (first - 2) * lineHeight);
    deps.previewEl.scrollTop = deps.editorEl.scrollTop;
  }

  function scheduleSave(): void {
    window.clearTimeout(saveTimer);
    saveTimer = window.setTimeout(() => void saveFile(false), 500);
  }

  async function saveFile(announce: boolean): Promise<boolean> {
    window.clearTimeout(saveTimer);
    if (!dirty || !openFileRelative) return true;
    const root = rootOrWarn();
    if (!root) return false;
    const relative = openFileRelative;
    let written = deps.editorEl.value;
    try {
      const hostId = deps.getHostId?.();
      await writeFileForPanel(hostId, root, relative, written);
      if (openFileRelative === relative && deps.editorEl.value !== written) {
        written = deps.editorEl.value;
        await writeFileForPanel(hostId, root, relative, written);
      }
    } catch (error) {
      deps.setStatus(String(error ?? t("chat.filesSaveFailed")), "error");
      return false;
    }
    if (openFileRelative === relative && deps.editorEl.value === written) dirty = false;
    else if (openFileRelative === relative) scheduleSave();
    if (announce && !dirty) deps.setStatus(t("chat.filesSaved"), "ok");
    return true;
  }

  async function openFile(
    relative: string,
    row?: HTMLElement,
    change?: FileChangePreview,
  ): Promise<void> {
    if (!(await saveFile(false))) return;
    const root = rootOrWarn();
    if (!root) return;
    try {
      const hostId = deps.getHostId?.();
      const file = await readFileForPanel(hostId, root, relative);
      openFileRelative = file.relativePath;
      openFileLanguage = file.language;
      dirty = false;
      deps.viewEl.hidden = false;
      deps.placeholderEl.hidden = true;
      const remoteImage = Boolean(file.isImage && hostId?.trim());
      deps.codeEl.hidden = !file.editable;
      deps.imageEl.hidden = !file.isImage || remoteImage;
      deps.sheetEl.hidden = !file.sheets;
      if (file.sheets) paintSheet(file.sheets, 0);
      deps.noticeEl.hidden = (file.editable || file.isImage || Boolean(file.sheets)) && !remoteImage;
      deps.noticeEl.textContent = remoteImage ? t("chat.filesBinary") : t("chat.filesBinary");
      const img = deps.imageEl.querySelector("img");
      if (img) {
        if (file.isImage && !remoteImage) {
          img.alt = file.name;
          img.title = t("chat.imageZoom");
          img.src = convertFileSrc(file.absolutePath);
        } else {
          img.removeAttribute("src");
        }
      }
      deps.fileNameEl.hidden = false;
      deps.fileNameEl.textContent = file.name;
      const shown = hasFileChange(change) ? change : fileChangeFor(file.relativePath);
      previewOn = canPreview(file.language);
      if (diffEl) diffEl.hidden = true;
      deps.listEl.querySelectorAll(".chat-files-item.is-active").forEach((item) => {
        item.classList.remove("is-active");
      });
      row?.classList.add("is-active");
      paintFile(file.content, file.language, file.editable, true, shown);
      if (file.editable && !previewOn && !deps.codeEl.classList.contains("is-inline-diff")) {
        deps.editorEl.focus();
        revealLines(file.content, shown?.lineStart, shown?.lineEnd);
      }
      noteOpenTab(file.name, file.relativePath);
      ensureFolderListed(file.relativePath);
    } catch (error) {
      deps.setStatus(String(error ?? t("chat.filesLoadFailed")), "error");
    }
  }

  deps.toggleEl.addEventListener("click", () => {
    if (mode !== "closed") {
      setOpen(false);
      return;
    }
    if (outsideRoot) {
      outsideRoot = null;
      listRelative = "";
    }
    rememberTree(false);
    setOpen(true);
    showList();
  });

  deps.closeEl.addEventListener("click", () => setOpen(false));
  deps.layoutEl.addEventListener("click", () => {
    layout = layout === "split" ? "cover" : "split";
    localStorage.setItem(LAYOUT_KEY, layout);
    if (mode !== "closed") setOpen(true);
    else syncLayoutButton();
  });
  deps.treeEl.addEventListener("click", () => {
    rememberTree(!treeCollapsed);
    syncTreeButton();
    if (!treeCollapsed) showList();
  });

  window.addEventListener("chat-open-workspace-file", (event) => {
    const detail = (event as CustomEvent<Partial<FileChangePreview> & { path?: string }>).detail;
    const projectRoot = deps.getRoot().trim();
    const hasRoot = Boolean(projectRoot) && projectRoot !== "—";
    const raw = detail?.path?.trim();
    if (!raw) return;
    const absolute = raw.startsWith("/") || raw.startsWith("~/");
    // Without a project only an absolute path can still open, as an outside file.
    if (!hasRoot && !absolute) {
      deps.setStatus(t("chat.filesNoFolder"), "warn");
      return;
    }
    const root = hasRoot ? projectRoot : "/";
    void findWorkspacePath({ root, query: raw })
      .catch(() => null)
      .then((match) => {
        if (!match) {
          deps.setStatus(t("chat.filesNotFound"), "warn");
          return;
        }
        let relative = match.relativePath;
        if (match.external) {
          const cut = relative.lastIndexOf("/");
          outsideRoot = match.isDir ? relative : relative.slice(0, cut) || "/";
          relative = match.isDir ? "" : relative.slice(cut + 1);
        } else if (!hasRoot) {
          // Find ran against "/", so its "relative" path is the absolute path
          // minus the leading slash. Open it as an outside file; openFile's
          // root guard would otherwise reject it for having no project.
          const absolutePath = `/${relative}`;
          const cut = absolutePath.lastIndexOf("/");
          outsideRoot = match.isDir ? absolutePath : absolutePath.slice(0, cut) || "/";
          relative = match.isDir ? "" : absolutePath.slice(cut + 1);
        } else {
          outsideRoot = null;
        }
        layout = "split";
        localStorage.setItem(LAYOUT_KEY, layout);
        rememberTree(false);
        setOpen(true);
        if (match.isDir) {
          listRelative = relative;
          showList();
          return;
        }
        void openFile(relative, undefined, {
          additions: detail.additions ?? 0,
          deletions: detail.deletions ?? 0,
          addedLines: detail.addedLines ?? [],
          deletedLines: detail.deletedLines ?? [],
          lineStart: detail.lineStart,
          lineEnd: detail.lineEnd,
        });
      });
  });

  browserBackEl?.addEventListener("click", () => {
    if (pageAt <= 0) return;
    pageAt -= 1;
    loadPageStop();
  });
  browserForwardEl?.addEventListener("click", () => {
    if (pageAt >= pageStops.length - 1) return;
    pageAt += 1;
    loadPageStop();
  });
  browserReloadEl?.addEventListener("click", () => {
    const stop = pageStops[pageAt];
    if (!stop) return;
    if (stop.kind === "file") pageHtml = deps.editorEl.value;
    loadPageStop();
  });
  browserAddressEl?.addEventListener("keydown", (event) => {
    if (event.key !== "Enter") return;
    const url = pageAddress(browserAddressEl.value);
    if (!url) {
      deps.setStatus(t("chat.browserBadAddress"), "warn");
      return;
    }
    pageStops = pageStops.slice(0, pageAt + 1);
    pageStops.push({ kind: "url", url });
    pageAt = pageStops.length - 1;
    loadPageStop();
  });
  uiAddEl?.addEventListener("click", () => {
    readUiStepsFromDom();
    uiSteps.push({ kind: "see", target: "", text: "" });
    paintUiSteps();
  });
  uiRunEl?.addEventListener("click", () => {
    void runUiSteps();
  });
  modePreviewEl?.addEventListener("click", () => {
    if (!canPreview(openFileLanguage) || previewOn) return;
    showRendered(deps.editorEl.value);
  });
  modeSourceEl?.addEventListener("click", () => {
    if (!previewOn) return;
    showSource();
  });
  deps.previewEl.addEventListener("click", () => {
    if (!deps.codeEl.classList.contains("is-inline-diff")) return;
    showEditableFile(deps.editorEl.value, openFileLanguage);
    deps.editorEl.focus();
  });
  deps.editorEl.addEventListener("scroll", () => {
    deps.previewEl.scrollTop = deps.editorEl.scrollTop;
    deps.previewEl.scrollLeft = deps.editorEl.scrollLeft;
  });
  deps.editorEl.addEventListener("input", () => {
    dirty = true;
    scheduleSave();
    const code = deps.previewEl.querySelector("code");
    if (code) code.innerHTML = highlightCode(deps.editorEl.value, openFileLanguage);
  });
  deps.editorEl.addEventListener("keydown", (event) => {
    if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "s") {
      event.preventDefault();
      void saveFile(true);
      return;
    }
    if (event.key === "Tab") {
      event.preventDefault();
      const start = deps.editorEl.selectionStart;
      const end = deps.editorEl.selectionEnd;
      deps.editorEl.setRangeText("  ", start, end, "end");
      deps.editorEl.dispatchEvent(new Event("input", { bubbles: true }));
    }
  });

  return {
    applyI18n() {
      deps.toggleEl.title = t("chat.filesToggleHint");
      deps.toggleEl.setAttribute("aria-label", t("chat.filesToggle"));
      deps.closeEl.title = t("chat.filesClose");
      deps.closeEl.setAttribute("aria-label", t("chat.filesClose"));
      if (!openFileRelative) deps.fileNameEl.textContent = t("chat.filesPreviewTitle");
      if (modeEl) modeEl.setAttribute("aria-label", t("chat.filesPreview"));
      if (modePreviewEl) modePreviewEl.textContent = t("chat.filesPreview");
      if (modeSourceEl) modeSourceEl.textContent = t("chat.filesSource");
      if (renderedFrameEl) renderedFrameEl.title = t("chat.filesPreview");
      if (browserBackEl) browserBackEl.setAttribute("aria-label", t("chat.browserBack"));
      if (browserForwardEl) browserForwardEl.setAttribute("aria-label", t("chat.browserForward"));
      if (browserReloadEl) browserReloadEl.setAttribute("aria-label", t("chat.browserReload"));
      if (browserAddressEl) browserAddressEl.placeholder = t("chat.browserAddress");
      if (uiAddEl) uiAddEl.textContent = t("chat.uiAdd");
      if (uiRunEl) uiRunEl.textContent = t("chat.uiRun");
      if (uiEl && !uiEl.hidden) paintUiSteps();
      syncLayoutButton();
      syncTreeButton();
      paintTabs();
    },
    syncRoot() {
      if (mode === "closed") return;
      const next = deps.getRoot().trim();
      const host = deps.getHostId?.()?.trim() || "";
      if (!next || next === "—") {
        if (!listedRoot) return;
        listedRoot = "";
        listedHost = "";
        outsideRoot = null;
        listRelative = "";
        if (openFileRelative) clearOpenFile();
        for (const item of deps.listEl.querySelectorAll(".chat-files-item, .chat-files-nest")) item.remove();
        deps.emptyEl.hidden = false;
        deps.emptyEl.textContent = t("chat.filesNoFolder");
        return;
      }
      if (next === listedRoot && host === listedHost) return;
      outsideRoot = null;
      listRelative = "";
      if (openFileRelative) clearOpenFile();
      showList();
    },
    isOpen: () => mode !== "closed",
    close: () => setOpen(false),
    isDirty: () => dirty,
  };
}
