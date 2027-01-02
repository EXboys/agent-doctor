import { getLocale } from "../i18n";
import { cancelTaskRun } from "../ipc";
import { isTaskRunActive } from "../task-runs-client";
import { islandHooks, islandState } from "./state";

const STOP_WAIT_MS = 8000;
const stopping = new Set<string>();
const failed = new Set<string>();

function repaint(): void {
  islandState.feedSig = "";
  islandState.reportedHeight = 0;
  if (islandState.lastView) islandHooks.render(islandState.lastView);
}

function stillRunning(id: string): boolean {
  const run = islandState.taskRuns.find((item) => item.id === id);
  return Boolean(run && isTaskRunActive(run));
}

function giveUp(id: string): void {
  stopping.delete(id);
  if (!stillRunning(id)) return;
  failed.add(id);
  repaint();
}

function stop(id: string): void {
  stopping.add(id);
  failed.delete(id);
  repaint();
  void cancelTaskRun(id)
    .catch(() => false)
    .then((accepted) => {
      if (!accepted) {
        giveUp(id);
        return;
      }
      window.setTimeout(() => {
        if (stopping.has(id)) giveUp(id);
      }, STOP_WAIT_MS);
    });
}

export function stopButton(id: string, inline = false): HTMLButtonElement {
  const en = getLocale() === "en";
  const button = document.createElement("button");
  button.type = "button";
  button.className = inline ? "island-stop-btn island-stop-btn-inline" : "island-stop-btn";
  button.disabled = stopping.has(id);
  button.textContent = button.disabled ? (en ? "Stopping…" : "正在停止…") : en ? "Stop" : "停止";
  button.addEventListener("click", (event) => {
    event.stopPropagation();
    stop(id);
  });
  return button;
}

export function appendStopFailure(item: HTMLElement, id: string): void {
  if (!failed.has(id)) return;
  if (!stillRunning(id)) {
    failed.delete(id);
    return;
  }
  const line = document.createElement("p");
  line.className = "island-stop-failed";
  line.setAttribute("role", "status");
  line.textContent =
    getLocale() === "en"
      ? "Couldn't stop this task. Tap Stop again, or stop it in the chat."
      : "没能停下这个任务，再点一次「停止」，或到对话里停止。";
  item.append(line);
}
