import { emit } from "@tauri-apps/api/event";
import { getLocale } from "../i18n";
import { islandOpenSession } from "../ipc";
import { buildResumePrompt, TASK_RUN_RESUME_EVENT } from "../task-resume";
import { t } from "../i18n";
import { dismissInterruptedTask } from "./interrupted-store";
import { canResumeTaskRun } from "./interrupted";
import type { IslandFeedRow } from "./state";
import type { TaskRun } from "../types";
import { islandHooks, islandState } from "./state";
import { ago, oneLine, paintIslandAvatar } from "./feed-view";
import { makeProjectPill } from "./backing";

const resuming = new Set<string>();

export function resumeInterruptedTask(run: TaskRun): void {
  if (!canResumeTaskRun(run) || resuming.has(run.id)) return;
  resuming.add(run.id);
  const en = getLocale() === "en";
  const text = buildResumePrompt(run, en ? "en" : "zh");
  void islandOpenSession(run.id)
    .catch(() => {})
    .then(() => emit(TASK_RUN_RESUME_EVENT, { sessionId: run.id, text }))
    .catch(() => {})
    .finally(() => {
      window.setTimeout(() => {
        resuming.delete(run.id);
        islandState.feedSig = "";
        if (islandState.lastView) islandHooks.render(islandState.lastView);
      }, 1200);
    });
}

export function dismissInterruptedHint(runId: string): void {
  dismissInterruptedTask(runId);
  islandState.feedSig = "";
  if (islandState.lastView) islandHooks.render(islandState.lastView);
}

export function renderInterruptedRow(row: IslandFeedRow, run: TaskRun | undefined): HTMLElement {
  const item = document.createElement("article");
  item.className = "island-row is-interrupted";
  item.dataset.id = row.id;

  const head = document.createElement("div");
  head.className = "island-row-head";
  const avatar = paintIslandAvatar(row.runtime, row.agent);
  const copy = document.createElement("span");
  copy.className = "island-copy";
  const headline = document.createElement("span");
  headline.className = "island-headline";
  const title = document.createElement("span");
  title.className = "island-preview";
  title.textContent = row.preview || row.agent;
  headline.append(title);
  const sub = document.createElement("span");
  sub.className = "island-sub";
  sub.textContent = t("island.interruptedHint");
  copy.append(headline, sub);
  const sent = oneLine(row.sent, 88);
  if (sent) {
    const you = document.createElement("span");
    you.className = "island-sub island-sub-quiet";
    you.textContent = `${t("island.you")}：${sent}`;
    copy.append(you);
  }
  const meta = document.createElement("span");
  meta.className = "island-meta";
  const projectPill = makeProjectPill(row.project);
  if (projectPill) meta.append(projectPill);
  const when = document.createElement("span");
  when.className = "island-when";
  when.textContent = ago(row.at);
  const badge = document.createElement("span");
  badge.className = "island-badge";
  badge.dataset.runtime = row.runtime;
  badge.textContent = row.badge;
  meta.append(when, badge);
  head.append(avatar, copy, meta);
  item.append(head);

  const actions = document.createElement("div");
  actions.className = "island-interrupted-actions";
  if (run && canResumeTaskRun(run)) {
    const resume = document.createElement("button");
    resume.type = "button";
    resume.className = "island-interrupted-resume";
    resume.disabled = resuming.has(run.id);
    resume.textContent = t("island.interruptedContinue");
    resume.addEventListener("click", (event) => {
      event.stopPropagation();
      resumeInterruptedTask(run);
    });
    actions.append(resume);
  }
  const dismiss = document.createElement("button");
  dismiss.type = "button";
  dismiss.className = "island-interrupted-dismiss";
  dismiss.textContent = t("island.interruptedDismiss");
  dismiss.addEventListener("click", (event) => {
    event.stopPropagation();
    dismissInterruptedHint(row.id);
  });
  actions.append(dismiss);
  item.append(actions);
  return item;
}