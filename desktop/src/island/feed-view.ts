import { actionsEl, backEl, detailEl, errorEl, islandHooks, islandState, root } from "./state";
import type { IslandFeedRow } from "./state";
import { t } from "../i18n";
import { foldPreview, stripMarkdown } from "../chat/format";
import { conversationTurns, latestExchange, makeProjectPill, projectForSessionId, rowsFromChat } from "./backing";
import { renderMarkdown } from "../markdown";
import { cancelTaskRun, islandOpenSession, islandSetReading } from "../ipc";
import { getLocale } from "../i18n";
import { mergeTaskRunsIntoIslandRows } from "./task-runs-adapter";
import { mergeIslandTaskChrome } from "./feed-merge";
import { readDismissedInterruptedIds } from "./interrupted-store";
import { renderInterruptedRow } from "./interrupted-view";
import { renderOutcomeRow } from "./outcome-view";
import { setAgentBrandIcon } from "../agent-brand";
import { setIslandComputerTaskTitle } from "./computer-bar";
import { parseFeedPayload, renderPlain, renderProactivePlanCard } from "./proactive-view";
import { appendPlanList, appendPlanProgress, appendResult, appendState, openExternalIcon, renderAskCard } from "./ask-view";

export function ago(at: number): string {
  const minutes = Math.max(0, Math.round((Date.now() - at) / 60000));
  if (minutes < 1) return t("island.justNow");
  if (minutes < 60) return t("island.minutesAgo", { n: String(minutes) });
  const hours = Math.round(minutes / 60);
  if (hours < 24) return t("island.hoursAgo", { n: String(hours) });
  return t("island.daysAgo", { n: String(Math.round(hours / 24)) });
}

export function oneLine(text: string, max = 78): string {
  const line = stripMarkdown(
    text
      .split("\n")
      .map((part) => part.trim())
      .find(Boolean) ?? "",
  );
  if (!line) return "";
  return line.length > max ? `${line.slice(0, max - 1)}…` : line;
}

export function renderConversation(row: IslandFeedRow): HTMLElement {
  const body = document.createElement("div");
  body.className = "island-row-body";
  const focused = row.id === islandState.openRowId;
  const turns = focused ? conversationTurns(row) : [];
  if (!focused) {
    const { you, reply } = latestExchange(row);
    if (you) {
      const said = document.createElement("div");
      said.className = "island-msg-you";
      said.dataset.role = t("island.you");
      said.textContent = you;
      body.append(said);
    }
    if (reply) appendReply(body, row.id, reply, false);
    return body;
  }
  turns.forEach((turn, idx) => {
    if (turn.role === "user") {
      const said = document.createElement("div");
      said.className = "island-msg-you";
      said.dataset.role = t("island.you");
      said.textContent = turn.content;
      body.append(said);
    } else {
      appendReply(body, `${row.id}:${idx}`, turn.content, true);
    }
  });
  if (row.working && turns[turns.length - 1]?.role === "user") {
    const waiting = document.createElement("p");
    waiting.className = "island-shot-waiting";
    waiting.textContent = t("island.stateWorking");
    body.append(waiting);
  }
  return body;
}

export function replyNeedsFold(reply: string): boolean {
  const plain = stripMarkdown(reply);
  const lines = plain
    .split("\n")
    .map((part) => part.trim())
    .filter(Boolean);
  return lines.length > 3 || plain.length > 80;
}

export function appendReply(body: HTMLElement, rowId: string, reply: string, unfolded = false): void {
  const focused = unfolded || (islandState.openRowId !== "" && islandState.openRowId === rowId);
  const fold = !focused && replyNeedsFold(reply);
  const open = fold && islandState.expandedReplyId === rowId;
  if (fold && !open) {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "island-reply-fold";
    const preview = document.createElement("span");
    preview.className = "island-reply-preview";
    preview.textContent = foldPreview(reply);
    const label = document.createElement("span");
    label.className = "island-reply-toggle";
    label.textContent = t("island.expandReply");
    button.append(preview, label);
    button.addEventListener("click", (event) => {
      event.stopPropagation();
      setReplyOpen(rowId);
    });
    body.append(button);
    return;
  }
  const answer = document.createElement("div");
  answer.className = "island-msg-reply island-md";
  answer.innerHTML = renderMarkdown(reply);
  for (const link of answer.querySelectorAll("a")) link.removeAttribute("href");
  body.append(answer);
  if (!fold) return;
  const toggle = document.createElement("button");
  toggle.type = "button";
  toggle.className = "island-reply-toggle";
  toggle.textContent = t("island.collapseReply");
  toggle.addEventListener("click", (event) => {
    event.stopPropagation();
    setReplyOpen("");
  });
  body.append(toggle);
}

export function setReplyOpen(rowId: string): void {
  islandState.expandedReplyId = rowId;
  islandState.feedSig = "";
  if (islandState.lastView) islandHooks.render(islandState.lastView);
  else renderFeed(islandState.lastRows);
}

export function toggleRow(id: string): void {
  const closing = islandState.openRowId === id;
  if (closing || islandState.openRowId !== id) islandState.expandedReplyId = "";
  islandState.openRowId = closing ? "" : id;
  islandState.reportedHeight = 0;
  void islandSetReading(islandState.openRowId !== "").catch(() => {});
  islandState.feedSig = "";
  if (errorEl) errorEl.hidden = true;
  if (islandState.lastView) islandHooks.render(islandState.lastView);
  else renderFeed(islandState.lastRows);
}

export function leaveFocus(): void {
  if (!islandState.openRowId) return;
  islandState.openRowId = "";
  islandState.expandedReplyId = "";
  islandState.snappedRowId = "";
  islandState.feedSig = "";
  islandState.reportedHeight = 0;
  void islandSetReading(false).catch(() => {});
  if (islandState.lastView) islandHooks.render(islandState.lastView);
  else renderFeed(islandState.lastRows);
}

export function applyFocusChrome(): void {
  const on = Boolean(islandState.openRowId) && !islandState.shot;
  root?.classList.toggle("is-focus", on);
  if (backEl) backEl.hidden = !on;
}

export function fieldCaret(): { el: HTMLInputElement | HTMLTextAreaElement; start: number; end: number } | null {
  const el = document.activeElement;
  if (!(el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement)) return null;
  if (!actionsEl?.contains(el)) return null;
  return {
    el,
    start: el.selectionStart ?? el.value.length,
    end: el.selectionEnd ?? el.value.length,
  };
}

export function restoreCaret(
  saved: { el: HTMLInputElement | HTMLTextAreaElement; start: number; end: number } | null,
): void {
  if (!saved?.el.isConnected) return;
  saved.el.focus();
  try {
    saved.el.setSelectionRange(saved.start, saved.end);
  } catch {
    // A hidden key field can reject a selection range.
  }
}

export function paintIslandAvatar(runtime: string, fallback: string): HTMLElement {
  const avatar = document.createElement("span");
  avatar.className = "island-avatar";
  avatar.dataset.runtime = runtime;
  setAgentBrandIcon(avatar, runtime);
  if (!avatar.querySelector(".agent-brand-img")) {
    avatar.textContent = (fallback.trim().charAt(0) || "?").toUpperCase();
  }
  return avatar;
}

export function renderFeed(rows: IslandFeedRow[]): void {
  if (!detailEl) return;
  islandState.lastRows = rows;
  const activeTaskRow = rows.find((row) => row.working) ?? rows.find((row) => row.current) ?? rows[0];
  if (activeTaskRow) {
    setIslandComputerTaskTitle(oneLine(activeTaskRow.sent || activeTaskRow.preview, 44));
  }
  if (islandState.openRowId && !rows.some((row) => row.id === islandState.openRowId)) islandState.openRowId = "";
  const showProactive = !islandState.openRowId && Boolean(islandState.activeProactivePlan);
  detailEl.hidden = rows.length === 0 && !showProactive;
  const shown = rows;
  const askSig = islandState.activePending
    ? `${islandState.activePending.requestId}\u0001${islandState.activePending.kind}\u0001${islandState.activePending.detail}`
    : "";
  const resultSig = islandState.lastResult ? `${islandState.lastResult.rowId}\u0001${islandState.lastResult.text}` : "";
  const proactiveSig = showProactive && islandState.activeProactivePlan
    ? `${islandState.activeProactivePlan.planId}\u0001${islandState.activeProactivePlan.proposals.map((p) => p.proposalId).join(",")}\u0001${islandState.proactiveResult?.text ?? ""}`
    : "";
  const sig = `${islandState.openRowId}\u0001${askSig}\u0001${resultSig}\u0001${proactiveSig}\u0001${JSON.stringify(shown)}`;
  if (sig === islandState.feedSig && (detailEl.querySelector(".island-row") || detailEl.querySelector(".island-proactive-card"))) return;
  islandState.feedSig = sig;
  detailEl.dataset.shown = `feed\u0001${sig}`;
  detailEl.classList.toggle("is-reading", Boolean(islandState.openRowId));
  const oldBody = detailEl.querySelector<HTMLElement>(".island-row-body");
  const stick = !oldBody || oldBody.scrollHeight - oldBody.scrollTop - oldBody.clientHeight < 24;
  const bodyScroll = oldBody?.scrollTop ?? 0;
  const scroll = detailEl.scrollTop;
  detailEl.replaceChildren();
  if (showProactive && islandState.activeProactivePlan) {
    detailEl.append(renderProactivePlanCard(islandState.activeProactivePlan));
  }
  const visible = islandState.openRowId ? shown.filter((row) => row.id === islandState.openRowId) : shown;
  for (const row of visible) {
    if (row.interrupted) {
      const run = islandState.taskRuns.find((item) => item.id === row.id);
      detailEl.append(renderInterruptedRow(row, run));
      continue;
    }
    if (row.outcome) {
      detailEl.append(renderOutcomeRow(row));
      continue;
    }
    const item = document.createElement("article");
    item.className = "island-row";
    if (row.needsYou) item.classList.add("is-needs-you");
    if (row.working) item.classList.add("is-working");
    if (row.current) item.classList.add("is-current");
    if (row.id === islandState.openRowId) item.classList.add("is-open");
    item.dataset.id = row.id;
    if (islandState.activePending && row.needsYou) {
      renderAskCard(item, row, islandState.activePending);
      detailEl.append(item);
      const body = item.querySelector<HTMLElement>(".island-row-body");
      if (body) body.scrollTop = stick ? body.scrollHeight : bodyScroll;
      continue;
    }
    const head = document.createElement(islandState.openRowId ? "div" : "button");
    if (head instanceof HTMLButtonElement) head.type = "button";
    head.className = "island-row-head";
    const avatar = paintIslandAvatar(row.runtime, row.agent);
    avatar.setAttribute("aria-label", row.agent);
    const copy = document.createElement("span");
    copy.className = "island-copy";
    const headline = document.createElement("span");
    headline.className = "island-headline";
    const open = row.id === islandState.openRowId;
    if (!open) {
      const title = document.createElement("span");
      title.className = "island-preview";
      title.textContent = row.preview || row.agent;
      headline.append(title);
      const youLine = oneLine(row.sent, 88);
      if (youLine) {
        const you = document.createElement("span");
        you.className = "island-sub";
        you.textContent = `${t("island.you")}：${youLine}`;
        copy.append(you);
      }
      const replyLine = oneLine(row.spoken, 88);
      if (replyLine && replyLine !== row.preview) {
        const reply = document.createElement("span");
        reply.className = "island-sub island-sub-quiet";
        reply.textContent = replyLine;
        copy.append(reply);
      }
    }
    copy.prepend(headline);
    appendPlanProgress(copy, row);
    const when = document.createElement("span");
    when.className = "island-when";
    when.textContent = ago(row.at);
    const projectPill = makeProjectPill(row.project);
    const meta = document.createElement("span");
    meta.className = "island-meta";
    if (open) {
      if (projectPill) headline.append(projectPill);
      headline.append(when);
      appendState(meta, row);
      if (row.working || row.needsYou) {
        const stopBtn = document.createElement("button");
        stopBtn.type = "button";
        stopBtn.className = "island-stop-btn";
        stopBtn.textContent = getLocale() === "en" ? "Stop" : "停止";
        stopBtn.addEventListener("click", (event) => {
          event.stopPropagation();
          stopBtn.disabled = true;
          void cancelTaskRun(row.id).catch(() => false);
        });
        meta.append(stopBtn);
      }
      const more = document.createElement("button");
      more.type = "button";
      more.className = "island-more";
      const moreLabel = document.createElement("span");
      moreLabel.textContent = t("island.more");
      more.append(moreLabel, openExternalIcon());
      more.addEventListener("click", () => {
        islandState.openRowId = "";
        void islandSetReading(false).catch(() => {});
        void islandOpenSession(row.id).catch(() => {});
      });
      meta.append(more);
    } else {
      const badge = document.createElement("span");
      badge.className = "island-badge";
      badge.dataset.runtime = row.runtime;
      badge.textContent = row.badge;
      if (projectPill) meta.append(projectPill);
      meta.append(when, badge);
      appendState(meta, row);
    }
    head.append(avatar, copy, meta);
    head.setAttribute("aria-expanded", String(open));
    if (head instanceof HTMLButtonElement) head.addEventListener("click", () => toggleRow(row.id));
    item.append(head);
    if (!open && (row.working || row.needsYou)) {
      const stopBtn = document.createElement("button");
      stopBtn.type = "button";
      stopBtn.className = "island-stop-btn island-stop-btn-inline";
      stopBtn.textContent = getLocale() === "en" ? "Stop" : "停止";
      stopBtn.addEventListener("click", (event) => {
        event.stopPropagation();
        stopBtn.disabled = true;
        void cancelTaskRun(row.id).catch(() => false);
      });
      item.append(stopBtn);
    }
    if (row.id === islandState.openRowId) {
      const panel = document.createElement("div");
      panel.className = "island-row-panel";
      appendResult(panel, row);
      const body = renderConversation(row);
      panel.append(body);
      appendPlanList(panel, row);
      item.append(panel);
      body.scrollTop = stick ? body.scrollHeight : bodyScroll;
    } else {
      appendResult(item, row);
    }
    detailEl.append(item);
  }
  detailEl.scrollTop = scroll;
  if (islandState.openRowId && islandState.openRowId !== islandState.snappedRowId) {
    islandState.snappedRowId = islandState.openRowId;
    const opened = detailEl.querySelector<HTMLElement>(
      `.island-row[data-id="${CSS.escape(islandState.openRowId)}"]`,
    );
    if (opened && !opened.classList.contains("is-ask")) {
      const top = opened.offsetTop - detailEl.offsetTop;
      const bottom = top + opened.offsetHeight;
      if (top < detailEl.scrollTop) {
        detailEl.scrollTop = top;
      } else if (bottom > detailEl.scrollTop + detailEl.clientHeight) {
        detailEl.scrollTop = Math.min(top, bottom - detailEl.clientHeight);
      }
    }
  }
}

export function renderDetail(raw: string): void {
  const parsed = parseFeedPayload(raw);
  islandState.activeProactivePlan = parsed?.proactivePlan ?? null;
  const fromSnapshot = parsed?.rows ?? null;
  const storeRows = islandState.cachedStore || !fromSnapshot?.length ? rowsFromChat() : [];
  let chosen: IslandFeedRow[];
  if (fromSnapshot && fromSnapshot.length > 0) {
    const snapLive = fromSnapshot.some((row) => row.working || row.needsYou);
    const maxSnapAt = Math.max(0, ...fromSnapshot.map((row) => row.at));
    const maxStoreAt = Math.max(0, ...storeRows.map((row) => row.at));
    chosen = !snapLive && maxStoreAt > maxSnapAt + 1000 ? storeRows : fromSnapshot;
  } else {
    chosen = storeRows;
  }
  const enriched = chosen.map((row) =>
    row.project ? row : { ...row, project: projectForSessionId(row.id) },
  );
  const mergedRuns = islandState.taskRuns.length
    ? mergeTaskRunsIntoIslandRows(enriched, islandState.taskRuns)
    : enriched;
  const rows = mergeIslandTaskChrome(mergedRuns, islandState.taskRuns, readDismissedInterruptedIds(), Date.now());
  if (rows.length > 0 || islandState.activeProactivePlan) renderFeed(rows);
  else renderPlain(raw);
}
