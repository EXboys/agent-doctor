/** Transient panel animations. Resting layouts remain defined by the existing styles. */
const DURATION = 220;
const EASING = "cubic-bezier(0.22, 1, 0.36, 1)";
const PAGES = ["is-settings", "is-knowledge", "is-schedule", "is-resources-page"];
type Name = "side" | "files" | "tree";
type FilesState = "closed" | "split" | "cover" | "page";
type SavedStyle = { el: HTMLElement; prop: string; value: string; priority: string };
type Track = { active: boolean; animations: Animation[]; timer: number; styles: SavedStyle[] };
interface Controller {
  prepare: () => void;
  sync: () => void;
  hideFiles: () => boolean;
}
let controller: Controller | null = null;
export function preparePanelSlide(): void { controller?.prepare(); }
export function syncPanelSlide(): void { controller?.sync(); }
export function deferFilesPanelHide(): boolean { return controller?.hideFiles() ?? false; }
const num = (value: string): number => Number.parseFloat(value) || 0;
const columnsOf = (el: HTMLElement): number[] => getComputedStyle(el).gridTemplateColumns.split(/\s+/).map(num);
const px = (n: number): string => n + "px";
const cssColumns = (values: number[]): string => px(values[0]) + " " + px(values[1]) + " minmax(0, 1fr)";
const splitterWidth = (): number => num(getComputedStyle(document.documentElement).getPropertyValue("--chat-splitter-w")) || 5;
const translate = (x: number): string => "translate3d(" + px(Math.abs(x) < 0.01 ? 0 : x) + ", 0, 0)";
const inset = (left: number): string => "inset(0px 0px 0px " + px(left) + ")";
export function bindChatPanelSlide(): void {
  if (controller || typeof MutationObserver !== "function") return;
  const shellEl = document.querySelector<HTMLElement>("#chat-shell");
  const mainEl = document.querySelector<HTMLElement>("#chat-main");
  const panelEl = document.querySelector<HTMLElement>("#chat-files-panel");
  const sideEl = shellEl?.querySelector<HTMLElement>(":scope > .chat-side");
  if (!shellEl || !mainEl || !panelEl || !sideEl) return;
  const shell = shellEl, main = mainEl, panel = panelEl, side = sideEl;
  const top = main.querySelector<HTMLElement>(":scope > .chat-top");
  const log = main.querySelector<HTMLElement>(":scope > .chat-log");
  const composer = main.querySelector<HTMLElement>(":scope > .chat-composer");
  const plan = main.querySelector<HTMLElement>(":scope > .chat-plan-dock");
  const treePane = panel.querySelector<HTMLElement>(".chat-files-tree-pane");
  const treeCol = panel.querySelector<HTMLElement>(".chat-files-tree-col");
  const breadcrumb = panel.querySelector<HTMLElement>("#chat-files-breadcrumb");
  const list = panel.querySelector<HTMLElement>("#chat-files-list");
  const toggle = document.querySelector<HTMLElement>("#chat-files-toggle");
  const reduced = window.matchMedia("(prefers-reduced-motion: reduce)");
  const narrow = window.matchMedia("(max-width: 560px)");
  const newTrack = (): Track => ({ active: false, animations: [], timer: 0, styles: [] });
  const tracks: Record<Name, Track> = { side: newTrack(), files: newTrack(), tree: newTrack() };
  let ready = false;
  const sideCollapsed = () => shell.classList.contains("is-side-collapsed") && !shell.classList.contains("is-settings");
  const treeCollapsed = () => panel.classList.contains("is-tree-collapsed");
  const filesState = (): FilesState => {
    if (PAGES.some((p) => main.classList.contains(p))) return "page";
    if (!main.classList.contains("is-files-open")) return "closed";
    return main.classList.contains("is-files-split") ? "split" : "cover";
  };
  const pageKey = () => PAGES.map((p) => shell.classList.contains(p) ? "1" : "0").join("");
  let lastSide = sideCollapsed();
  let lastFiles = filesState();
  let lastTree = treeCollapsed();
  let lastPage = pageKey();
  const blockedElements = new WeakSet<HTMLElement>();
  function block(el: HTMLElement | null, blocked: boolean, aria = false): void {
    if (!el) return;
    if (blocked && !el.hasAttribute("inert")) {
      el.setAttribute("inert", "");
      blockedElements.add(el);
    } else if (!blocked && blockedElements.has(el)) {
      el.removeAttribute("inert");
      blockedElements.delete(el);
    }
    if (aria) {
      if (blocked) el.setAttribute("aria-hidden", "true");
      else el.removeAttribute("aria-hidden");
    }
  }

  function focusVisible(elements: (HTMLElement | null)[]): void {
    for (const el of elements) {
      if (el && !el.closest("[inert], [hidden]") && el.getClientRects().length > 0 &&
          getComputedStyle(el).visibility !== "hidden") {
        el.focus({ preventScroll: true });
        return;
      }
    }
  }

  function accessibility(): void {
    const collapsed = sideCollapsed();
    if (collapsed && side.contains(document.activeElement)) {
      focusVisible(Array.from(document.querySelectorAll<HTMLElement>(".chat-side-expand")));
    }
    block(side, collapsed, true);
    block(document.querySelector<HTMLElement>("#chat-splitter-sessions"), collapsed);
    const closed = !main.classList.contains("is-files-open");
    if (closed && panel.contains(document.activeElement)) focusVisible([toggle]);
    block(panel, closed);
    const folded = treeCollapsed();
    if (folded && (breadcrumb?.contains(document.activeElement) || list?.contains(document.activeElement))) {
      focusVisible([document.querySelector<HTMLElement>("#chat-files-tree")]);
    }
    block(breadcrumb, folded, true);
    block(list, folded, true);
  }

  function allowed(): boolean {
    return ready && !document.hidden && !reduced.matches &&
      !document.body.classList.contains("chat-is-resizing") &&
      typeof shell.animate === "function";
  }

  function notify(name: string): void {
    document.dispatchEvent(new Event(name));
  }

  function setStyle(tr: Track, el: HTMLElement, prop: string, value: string): void {
    if (!tr.styles.some((s) => s.el === el && s.prop === prop)) {
      tr.styles.push({ el, prop, value: el.style.getPropertyValue(prop), priority: el.style.getPropertyPriority(prop) });
    }
    el.style.setProperty(prop, value);
  }

  function add(tr: Track, el: HTMLElement | null, from: Keyframe, to: Keyframe): void {
    if (!el) return;
    if (Object.keys(from).every((key) => (from as Record<string, unknown>)[key] === (to as Record<string, unknown>)[key])) return;
    tr.animations.push(el.animate([from, to], { duration: DURATION, easing: EASING, fill: "both" }));
  }

  function finish(name: Name, refresh = true): void {
    const tr = tracks[name];
    if (!tr.active) return;
    tr.active = false;
    window.clearTimeout(tr.timer);
    for (const animation of tr.animations) {
      animation.onfinish = null;
      animation.cancel();
    }
    tr.animations = [];
    for (const s of tr.styles) {
      if (s.value) s.el.style.setProperty(s.prop, s.value, s.priority);
      else s.el.style.removeProperty(s.prop);
    }
    tr.styles = [];
    if (name === "side") delete shell.dataset.sideSlide;
    if (name === "files") {
      delete main.dataset.filesSlide;
      panel.hidden = !main.classList.contains("is-files-open");
      for (const el of [top, log, composer, plan]) block(el, false);
    }
    if (name === "tree") delete panel.dataset.treeSlide;
    if (refresh) notify("ad-panel-slide-end");
  }

  function start(name: Name): void {
    const tr = tracks[name];
    if (!tr.active) return;
    if (!tr.animations.length) {
      finish(name);
      return;
    }
    tr.animations[0].onfinish = () => finish(name);
    tr.timer = window.setTimeout(() => finish(name), DURATION + 120);
  }

  function finishAll(): void {
    finish("tree", false);
    finish("files", false);
    finish("side", false);
    if (!main.classList.contains("is-files-open")) panel.hidden = true;
    notify("ad-panel-slide-end");
  }

  type FilesVisual = { left: number; width: number; clip: number; chat: number };

  function clipOf(el: HTMLElement): number {
    const value = getComputedStyle(el).clipPath;
    if (!value || !value.startsWith("inset(")) return 0;
    const parts = value.slice(6, value.indexOf(")")).trim().split(" ").filter(Boolean).map(num);
    return parts[3] ?? parts[1] ?? parts[0] ?? 0;
  }

  function readFiles(): FilesVisual {
    const mr = main.getBoundingClientRect();
    const pr = panel.getBoundingClientRect();
    const chat = columnsOf(main)[0] || main.clientWidth;
    if (!tracks.files.active && filesState() === "closed") {
      return { left: main.clientWidth, width: 0, clip: 0, chat };
    }
    return {
      left: pr.left - mr.left - main.clientLeft,
      width: pr.width,
      clip: clipOf(panel),
      chat,
    };
  }

  const title = top?.querySelector<HTMLElement>(".chat-title-wrap") ?? null;
  const actions = top?.querySelector<HTMLElement>(".chat-top-actions") ?? null;
  const treeButton = document.querySelector<HTMLElement>("#chat-files-tree");
  const chatSplitter = document.querySelector<HTMLElement>("#chat-splitter-chat-files");

  function capture() {
    const sr = shell.getBoundingClientRect();
    const mr = main.getBoundingClientRect();
    const pr = panel.getBoundingClientRect();
    const hiddenSide = sideCollapsed() && !tracks.side.active;
    const origin = shell.classList.contains("is-resources-open") && !PAGES.some(p => shell.classList.contains(p)) ? 320 : 0;
    return {
      side: hiddenSide ? origin - num(getComputedStyle(shell).getPropertyValue("--chat-side-w")) - splitterWidth()
        : side.getBoundingClientRect().left - sr.left,
      mainLeft: mr.left - sr.left,
      title: title && title.getClientRects().length ? title.getBoundingClientRect().left - mr.left : null,
      files: readFiles(),
      treeLeft: treePane ? treePane.getBoundingClientRect().left - pr.left - panel.clientLeft : 0,
      treeWidth: treePane?.getBoundingClientRect().width ?? 0,
      treeButton: treeButton ? treeButton.getBoundingClientRect().left - pr.left - panel.clientLeft : 0,
      treeOpacity: treeCol && tracks.tree.active ? num(getComputedStyle(treeCol).opacity) : treeCollapsed() ? 0 : 1,
    };
  }
  type Snapshot = ReturnType<typeof capture>;
  let snapshot: Snapshot | null = null;
  let cleanupQueued = false;

  function prepare(): void {
    if (!allowed()) return;
    if (!snapshot) snapshot = capture();
    if (!cleanupQueued) {
      cleanupQueued = true;
      queueMicrotask(() => {
        cleanupQueued = false;
        sync();
      });
    }
  }

  function slideSide(before: Snapshot): void {
    finish("side", false);
    if (narrow.matches || !allowed()) return;
    const collapsed = sideCollapsed();
    const natural = num(getComputedStyle(shell).getPropertyValue("--chat-side-w"));
    const gap = splitterWidth();
    const resources = shell.classList.contains("is-resources-open") && !PAGES.some(p => shell.classList.contains(p));
    const origin = resources ? 320 : 0;
    const sr = shell.getBoundingClientRect();
    const mr = main.getBoundingClientRect();
    const targetLeft = mr.left - sr.left;
    const right = mr.right - sr.left;
    const insetValue = num(getComputedStyle(shell).getPropertyValue("--chat-main-inset"));
    const wide = Math.max(mr.width, right - origin - insetValue);

    const tr = tracks.side;
    tr.active = true;
    shell.dataset.sideSlide = resources ? "resources" : "normal";
    setStyle(tr, main, "grid-column", String(collapsed ? (resources ? 2 : 1) : (resources ? 4 : 3)));
    setStyle(tr, main, "grid-row", "1");
    setStyle(tr, main, "width", px(wide));
    setStyle(tr, main, "max-width", "none");
    setStyle(tr, main, "justify-self", "start");
    setStyle(tr, side, "left", px(origin));

    const fromSide = before.side - origin;
    const toSide = collapsed ? -(natural + gap) : 0;
    const sideFrame = (x: number): Keyframe => resources
      ? { transform: translate(x), clipPath: inset(Math.max(0, -x)) }
      : { transform: translate(x) };
    add(tr, side, sideFrame(fromSide), sideFrame(toSide));
    add(tr, main, { transform: translate(before.mainLeft - targetLeft) }, { transform: translate(0) });

    if (title && before.title !== null && title.getClientRects().length) {
      const local = title.getBoundingClientRect().left - main.getBoundingClientRect().left;
      add(tr, title, { transform: translate(before.title - local) }, { transform: translate(0) });
    }

    // Keep right-edge controls visible while the wide main area moves.
    const fromRight = -(before.mainLeft + wide - right);
    const toRight = -(targetLeft + wide - right);
    const state = filesState();
    if (!tracks.files.active && (state === "split" || state === "cover")) {
      // Anchor the files panel to the visible right edge while its clipped
      // left edge continues to follow the moving chat area.
      const frame = (x: number): Keyframe => ({ transform: translate(x), clipPath: inset(Math.max(0, -x)) });
      add(tr, panel, frame(fromRight), frame(toRight));
    } else if (!tracks.files.active && state === "closed" && actions) {
      add(tr, actions, { transform: translate(fromRight) }, { transform: translate(toRight) });
    }
    start("side");
  }

  function slideFiles(before: Snapshot, previous: FilesState, next: FilesState): void {
    const wasActive = tracks.files.active;
    finish("tree", false);
    finish("files", false);
    // A sidebar transition may compensate right-edge controls; release those
    // controls if the files panel starts its own transition.
    tracks.side.animations = tracks.side.animations.filter(a => {
      const target = (a.effect as KeyframeEffect | null)?.target;
      if (target === panel || target === actions || target === chatSplitter) {
        a.cancel();
        return false;
      }
      return true;
    });
    panel.hidden = !main.classList.contains("is-files-open");
    if (previous === "page" || next === "page") return;

    if (next !== "closed") notify("ad-panel-slide-measure");
    const target = readFiles();
    const tr = tracks.files;
    tr.active = true;
    const switching = previous !== "closed" && next !== "closed";
    const clipped = switching || (next !== "closed" && before.files.clip > 0);
    main.dataset.filesSlide = switching ? "split" : "cover";
    const width = main.clientWidth;
    let from = { ...before.files };
    let to = { ...target };
    let panelWidth: number;

    if (next === "closed") {
      panelWidth = from.width;
      to = { ...from, left: width };
    } else if (clipped) {
      panelWidth = width;
      if (from.width <= 0) from = { left: width, width, clip: 0, chat: from.chat };
      const visibleLeft = from.left + from.clip;
      if (Math.abs(from.width - width) > 1) {
        // Preserve the visible edges of an interrupted split slide.
        const visibleRight = from.left + from.width;
        const translated = Math.max(0, visibleRight - width);
        from = { ...from, left: translated, width, clip: Math.max(0, visibleLeft - translated) };
      }
      to = { ...target, left: 0, width, clip: Math.max(0, target.left) };
    } else {
      panelWidth = target.width;
      from = previous === "closed"
        ? { left: width, width: panelWidth, clip: 0, chat: width }
        : from;
      to = { ...target, clip: 0 };
    }

    if (switching) {
      let chat: number;
      if (wasActive) chat = before.files.chat;
      else if (previous === "split") chat = before.files.chat;
      else if (next === "split") chat = target.chat;
      else chat = width;
      if (chat >= width - 1) {
        main.dataset.filesSlide = "cover";
      } else {
        setStyle(tr, main, "grid-template-columns", cssColumns([chat, splitterWidth()]));
        if (plan) setStyle(tr, plan, "right", px(Math.max(0, width - chat) + 18));
      }
    }

    setStyle(tr, panel, "width", px(panelWidth));
    const useClip = from.clip > 0 || to.clip > 0;
    const frame = (g: FilesVisual): Keyframe => useClip
      ? { transform: translate(g.left), clipPath: inset(g.clip) }
      : { transform: translate(g.left) };
    tr.animations.push(panel.animate([frame(from), frame(to)], { duration: DURATION, easing: EASING, fill: "both" }));

    if (next === "cover") {
      for (const el of [top, log, composer, plan]) {
        if (el?.contains(document.activeElement)) focusVisible([document.querySelector<HTMLElement>("#chat-files-close")]);
        block(el, true);
      }
    }
    start("files");
  }

  function slideTree(before: Snapshot): void {
    finish("tree", false);
    const state = filesState();
    if ((state !== "split" && state !== "cover") || !treePane || !treeCol) return;

    const collapsed = treeCollapsed();
    const pr = panel.getBoundingClientRect();
    const origin = pr.left + panel.clientLeft;
    const targetLeft = treePane.getBoundingClientRect().left - origin;
    const targetWidth = treePane.getBoundingClientRect().width;
    const targetButton = treeButton ? treeButton.getBoundingClientRect().left - origin : 0;
    const preferred = panel.style.getPropertyValue("--files-tree-w-user");
    const natural = collapsed
      ? (before.treeWidth > 29 ? before.treeWidth : preferred.endsWith("px") ? num(preferred) : panel.clientWidth / 2)
      : targetWidth;

    const tr = tracks.tree;
    tr.active = true;
    panel.dataset.treeSlide = collapsed ? "close" : "open";
    setStyle(tr, treePane, "width", px(Math.max(28, natural)));

    const baseLeft = treePane.getBoundingClientRect().left - origin;
    const baseButton = treeButton ? treeButton.getBoundingClientRect().left - origin : 0;
    const from = before.treeLeft - baseLeft;
    const to = targetLeft - baseLeft;
    tr.animations.push(treePane.animate(
      [{ transform: translate(from) }, { transform: translate(to) }],
      { duration: DURATION, easing: EASING, fill: "both" },
    ));
    if (treeButton) {
      add(tr, treeButton,
        { transform: translate(before.treeButton - baseButton - from) },
        { transform: translate(targetButton - baseButton - to) });
    }
    const opacity = collapsed ? 0 : 1;
    add(tr, treeCol, { opacity: before.treeOpacity }, { opacity });
    add(tr, breadcrumb, { opacity: before.treeOpacity }, { opacity });
    start("tree");
  }

  function sync(): void {
    const nextSide = sideCollapsed(), nextFiles = filesState(), nextTree = treeCollapsed(), nextPage = pageKey();
    const before = snapshot;
    snapshot = null;

    const previousFiles = lastFiles;
    const sideChanged = nextSide !== lastSide, filesChanged = nextFiles !== lastFiles;
    const treeChanged = nextTree !== lastTree, pageChanged = nextPage !== lastPage;
    lastSide = nextSide;
    lastFiles = nextFiles;
    lastTree = nextTree;
    lastPage = nextPage;

    if (sideChanged || filesChanged || treeChanged || pageChanged) {
      accessibility();
      if (pageChanged || !allowed() || !before) {
        finishAll();
      } else {
        if (sideChanged) slideSide(before);
        if (filesChanged) slideFiles(before, previousFiles, nextFiles);
        if (treeChanged && !filesChanged) slideTree(before);
      }
    }
    const hidden = !main.classList.contains("is-files-open") && !tracks.files.active;
    if (panel.hidden !== hidden) panel.hidden = hidden;
  }

  controller = {
    prepare,
    sync,
    hideFiles: () => allowed() && snapshot !== null && (lastFiles === "split" || lastFiles === "cover"),
  };
  accessibility();

  const observer = new MutationObserver(() => {
    if (document.body.classList.contains("chat-is-resizing")) {
      if (tracks.side.active || tracks.files.active || tracks.tree.active) finishAll();
    }
    if (snapshot || sideCollapsed() !== lastSide || filesState() !== lastFiles ||
        treeCollapsed() !== lastTree || pageKey() !== lastPage) sync();
  });
  for (const el of [shell, main, panel, document.body]) {
    observer.observe(el, { attributes: true, attributeFilter: ["class"] });
  }

  window.addEventListener("resize", () => {
    if (tracks.side.active || tracks.files.active || tracks.tree.active) finishAll();
  });
  document.addEventListener("visibilitychange", () => {
    if (document.hidden) finishAll();
  });
  const onMotion = () => { if (reduced.matches) finishAll(); };
  if (typeof reduced.addEventListener === "function") reduced.addEventListener("change", onMotion);
  else reduced.addListener(onMotion);

  shell.dataset.panelSlide = "bound";
  requestAnimationFrame(() => requestAnimationFrame(() => {
    sync();
    accessibility();
    ready = true;
  }));
}
