import { detailEl, errorEl, islandHooks, islandState, root, scrollHintEl, titleEl } from "./state";
import { islandSetContentHeight } from "../ipc";
import type { IslandView } from "./track";
import { applyFocusChrome, currentRows, fieldCaret, renderDetail, restoreCaret } from "./feed-view";
import { resolveActivePendingFromTaskRuns } from "./task-runs-adapter";
import { t } from "../i18n";
import { resolveCollapsedIslandTitle } from "./collapsed-title";
import { readDismissedInterruptedIds } from "./interrupted-store";
import { placeActions, renderActions } from "./ask-view";
import { renderShotCard, shotReplyText } from "./shot-view";
import { keepReplyDraft, restoreReplyDraft } from "./fold";
import { boot } from "./events";

if (/\bWindows\b/.test(navigator.userAgent)) {
  document.documentElement.dataset.os = "windows";
  document.documentElement.classList.add("is-status-chip");
}
export function marginsOf(el: Element): number {
  const style = getComputedStyle(el);
  return (parseFloat(style.marginTop) || 0) + (parseFloat(style.marginBottom) || 0);
}

/** Natural height of an open conversation row, before flex clamps or stretches its scroll body. */
export function openRowContentHeight(row: HTMLElement): number {
  const style = getComputedStyle(row);
  let height =
    (parseFloat(style.paddingTop) || 0) +
    (parseFloat(style.paddingBottom) || 0) +
    (parseFloat(style.borderTopWidth) || 0) +
    (parseFloat(style.borderBottomWidth) || 0);
  for (const part of row.children) {
    if (!(part instanceof HTMLElement) || part.getClientRects().length === 0) continue;
    if (part.classList.contains("island-row-panel")) {
      const panelStyle = getComputedStyle(part);
      let panelHeight =
        (parseFloat(panelStyle.paddingTop) || 0) +
        (parseFloat(panelStyle.paddingBottom) || 0) +
        (parseFloat(panelStyle.borderTopWidth) || 0) +
        (parseFloat(panelStyle.borderBottomWidth) || 0);
      let visible = 0;
      for (const item of part.children) {
        if (!(item instanceof HTMLElement) || item.getClientRects().length === 0) continue;
        const inner = item.classList.contains("island-row-body")
          ? blockContentHeight(item)
          : item.offsetHeight;
        panelHeight += marginsOf(item) + inner;
        visible += 1;
      }
      const gap = parseFloat(panelStyle.rowGap) || parseFloat(panelStyle.gap) || 0;
      if (visible > 1 && gap > 0) panelHeight += gap * (visible - 1);
      height += marginsOf(part) + panelHeight;
    } else {
      height += marginsOf(part) + part.offsetHeight;
    }
  }
  return height;
}

/** Rows, not the stretched frame. A tall window must not keep the next measure tall. */
export function listContentHeight(list: HTMLElement): number {
  if (!root?.classList.contains("is-focus")) return blockContentHeight(list);
  const style = getComputedStyle(list);
  let height =
    (parseFloat(style.paddingTop) || 0) +
    (parseFloat(style.paddingBottom) || 0) +
    (parseFloat(style.borderTopWidth) || 0) +
    (parseFloat(style.borderBottomWidth) || 0);
  for (const child of list.children) {
    if (!(child instanceof HTMLElement) || child.getClientRects().length === 0) continue;
    const rowHeight =
      child.classList.contains("island-row") && child.classList.contains("is-open")
        ? openRowContentHeight(child)
        : child.offsetHeight;
    height += marginsOf(child) + rowHeight;
  }
  return height;
}

/** Content height, including the gap between rows. A shrunk card must not hide the send button. */
export function blockContentHeight(block: HTMLElement): number {
  const style = getComputedStyle(block);
  let height =
    (parseFloat(style.paddingTop) || 0) +
    (parseFloat(style.paddingBottom) || 0) +
    (parseFloat(style.borderTopWidth) || 0) +
    (parseFloat(style.borderBottomWidth) || 0);
  let visible = 0;
  for (const child of block.children) {
    if (!(child instanceof HTMLElement) || child.getClientRects().length === 0) continue;
    height += marginsOf(child) + child.offsetHeight;
    visible += 1;
  }
  const gap = parseFloat(style.rowGap) || parseFloat(style.gap) || 0;
  if (visible > 1 && gap > 0) height += gap * (visible - 1);
  return height;
}

/** The window is sized from this, so the rows fit without a scrollbar. */
export function reportHeight(): void {
  if (!root?.classList.contains("is-expanded")) return;
  const body = root.querySelector<HTMLElement>(".island-body");
  if (!body) return;
  const style = getComputedStyle(root);
  const notch = parseFloat(style.getPropertyValue("--island-notch")) || 0;
  const topBand = Math.max(0, (parseFloat(style.paddingTop) || 0) - notch);
  let height = (parseFloat(style.paddingBottom) || 0) + topBand;
  const pill = root.querySelector<HTMLElement>(".island-pill");
  if (pill && pill.getClientRects().length > 0) {
    height += pill.offsetHeight + (parseFloat(getComputedStyle(body).marginTop) || 0);
  }
  for (const child of body.children) {
    if (!(child instanceof HTMLElement) || child.getClientRects().length === 0) continue;
    const list = child.classList.contains("island-read-frame")
      ? child.querySelector<HTMLElement>(".island-read")
      : null;
    const measured =
      list && !list.hidden
        ? listContentHeight(list)
        : child.id === "island-shot-card"
          ? blockContentHeight(child)
          : child.offsetHeight;
    height += marginsOf(child) + measured;
  }
  height = Math.ceil(height);
  if (Math.abs(height - islandState.reportedHeight) < 2) return;
  islandState.reportedHeight = height;
  void islandSetContentHeight(height).catch(() => {});
}

export function render(view: IslandView): void {
  const caret = fieldCaret();
  islandState.lastView = view;
  if (!root || !titleEl || !detailEl) return;
  root.hidden = !view.shown;
  const wasExpanded = root.classList.contains("is-expanded");
  if (wasExpanded !== view.expanded) {
    window.getSelection()?.removeAllRanges();
  }
  if (!view.expanded) {
    islandState.pointerInside = false;
    islandState.snappedRowId = "";
    islandState.reportedHeight = 0;
    islandState.expandedReplyId = "";
    if (islandState.openRowId) {
      islandState.openRowId = "";
      islandState.feedSig = "";
    }
  }
  const wasHud = root.classList.contains("is-computer-hud");
  const isHud = Boolean(view.computerHud);
  root.classList.toggle("is-expanded", view.expanded);
  root.classList.toggle("is-computer-hud", isHud);
  if (wasHud !== isHud) {
    islandState.reportedHeight = 0;
  }
  root.classList.toggle("is-attention", view.attention);
  islandState.activePending = view.expanded ? resolveActivePendingFromTaskRuns(islandState.taskRuns, view.pending) : null;
  const rows = currentRows(view);
  const toast = !view.expanded && islandState.lastResult && Date.now() < islandState.lastResult.until ? islandState.lastResult : null;
  let title = toast ? toast.short : view.title || t("island.idle");
  let tone = toast ? "" : view.tone || "";
  const collapsed = resolveCollapsedIslandTitle({
    view,
    rows,
    taskRuns: islandState.taskRuns,
    taskEvents: islandState.taskEvents,
    dismissedInterrupted: readDismissedInterruptedIds(),
    now: Date.now(),
    hasResultToast: Boolean(toast),
  });
  if (collapsed && !view.expanded) {
    title = collapsed.title || title;
    if (collapsed.tone) tone = collapsed.tone;
  }
  root.dataset.tone = tone;
  root.classList.toggle("is-done", Boolean(toast?.ok) || tone === "done");
  root.classList.toggle("is-failed", tone === "failed");
  titleEl.textContent = title;
  renderDetail(view, rows);
  keepReplyDraft();
  renderActions(view);
  restoreReplyDraft();
  placeActions(view);
  restoreCaret(caret);
  if (view.expanded) {
    requestAnimationFrame(() => {
      reportHeight();
      syncScrollHint();
    });
  } else if (scrollHintEl) {
    scrollHintEl.hidden = true;
  }
  if (islandState.shotError && errorEl) {
    errorEl.hidden = false;
    errorEl.classList.remove("is-info");
    errorEl.textContent = islandState.shotError;
  } else if (!view.pending && errorEl) {
    errorEl.hidden = true;
  }
  if (islandState.shot && !toast) {
    if (islandState.shot.phase === "compose" && !view.attention) {
      titleEl.textContent = t(islandState.shot.paths.length > 1 ? "island.shotPendingMany" : "island.shotPending");
    } else if (islandState.shot.phase === "sent" && !shotReplyText()) {
      titleEl.textContent =
        islandState.shot.status === "queued"
          ? t("island.shotQueued")
          : t(islandState.shot.paths.length > 1 ? "island.shotLookingMany" : "island.shotLooking");
    }
  }
  renderShotCard();
  applyFocusChrome();
}

/** Shown only while more conversations sit below the visible edge. */
export function syncScrollHint(): void {
  if (!scrollHintEl || !detailEl) return;
  if (root?.classList.contains("is-shot") || root?.classList.contains("is-focus")) {
    scrollHintEl.hidden = true;
    return;
  }
  const moreBelow =
    !detailEl.hidden &&
    detailEl.scrollHeight > detailEl.clientHeight + 8 &&
    detailEl.scrollTop + detailEl.clientHeight < detailEl.scrollHeight - 8;
  scrollHintEl.hidden = !moreBelow;
}

islandHooks.render = render;
islandHooks.reportHeight = reportHeight;
islandHooks.syncScrollHint = syncScrollHint;

boot();
