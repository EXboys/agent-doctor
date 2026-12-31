import { getLocale } from "./i18n";
import { emit } from "@tauri-apps/api/event";
import { cancelTaskRun, islandOpenSession } from "./ipc";
import { isTaskRunActive, isTaskRunInterrupted, subscribeTaskRuns, summarizeHomeTasks, type HomeTasksSummary, type TaskEvent } from "./task-runs-client";
import { buildResumePrompt, TASK_RUN_RESUME_EVENT } from "./task-resume";
export { summarizeHomeTasks, type HomeTasksSummary };
import type { TaskRun } from "./types";

function runtimeLabel(runtime: string): string {
  switch (runtime) {
    case "claude-code":
      return "Claude";
    case "codex":
      return "Codex";
    case "doctor":
      return "Doctor";
    case "openclaw":
      return "OpenClaw";
    case "hermes":
      return "Hermes";
    case "deepseek-harness":
      return "DeepSeek";
    case "node-pool":
      return "Pool";
    default:
      return runtime || "Agent";
  }
}

function statusText(status: TaskRun["status"], en: boolean): string {
  switch (status) {
    case "running":
      return en ? "Running" : "运行中";
    case "waiting_approval":
      return en ? "Needs approval" : "待处理";
    case "succeeded":
      return en ? "Done" : "已完成";
    case "failed":
      return en ? "Failed" : "失败";
    case "cancelled":
      return en ? "Stopped" : "已停止";
    case "timed_out":
      return en ? "Timed out" : "已超时";
    case "interrupted":
      return en ? "Interrupted" : "已中断";
  }
}

function summaryHeading(summary: HomeTasksSummary, en: boolean): string {
  if (summary.active.length === 0 && summary.interrupted.length > 0) {
    return en
      ? `${summary.interrupted.length} interrupted by restart`
      : `${summary.interrupted.length} 个任务因重启中断`;
  }
  if (summary.active.length > 0) {
    const runningText = en
      ? `${summary.active.length} running`
      : `${summary.active.length} 个运行中`;
    if (summary.waiting.length > 0) {
      const waitText = en
        ? `${summary.waiting.length} waiting`
        : `${summary.waiting.length} 个待处理`;
      return `${runningText} · ${waitText}`;
    }
    return runningText;
  }
  return en
    ? `Recent tasks (${summary.recent.length})`
    : `最近任务 (${summary.recent.length})`;
}

function planBadge(run: TaskRun): string {
  if (!run.plan.length) return "";
  const done = run.plan.filter((item) => item.state === "done").length;
  return `${done}/${run.plan.length}`;
}

function rowTitle(run: TaskRun, en: boolean): string {
  const detail = run.detail.trim() || run.summary.trim();
  if (detail) return detail.length > 44 ? `${detail.slice(0, 44)}…` : detail;
  if (run.workspace_name) return run.workspace_name;
  return run.kind === "knowledge"
    ? (en ? "Knowledge sync" : "知识库整理")
    : runtimeLabel(run.runtime);
}

export function latestHomeTaskEvent(events: readonly TaskEvent[]): TaskEvent | null {
  return (
    events.find((ev) => ev.kind === "waiting_approval") ??
    events.find((ev) => ev.kind === "interrupted") ??
    events.find((ev) => ev.kind === "failed" || ev.kind === "completed") ??
    null
  );
}

export function initHomeTasks() {
  const root = document.querySelector<HTMLElement>("#home-tasks");
  let runs: TaskRun[] = [];
  let events: TaskEvent[] = [];
  let expanded = false;
  const stopping = new Set<string>();
  const resuming = new Set<string>();

  function render(): void {
    if (!root) return;
    const summary = summarizeHomeTasks(runs);
    if (!summary.visible) {
      root.hidden = true;
      root.replaceChildren();
      return;
    }
    root.hidden = false;
    const en = getLocale() === "en";

    const bar = document.createElement("button");
    bar.type = "button";
    bar.className = "home-tasks-bar";
    bar.setAttribute("aria-expanded", String(expanded));
    if (summary.waiting.length > 0) bar.classList.add("has-waiting");
    else if (summary.active.length === 0 && summary.interrupted.length > 0) bar.classList.add("has-interrupted");
    else if (summary.active.length > 0) bar.classList.add("has-active");

    const dot = document.createElement("span");
    dot.className = "home-tasks-dot";
    dot.setAttribute("aria-hidden", "true");

    const label = document.createElement("span");
    label.className = "home-tasks-summary";
    const latestEv = latestHomeTaskEvent(events);
    const heading = summaryHeading(summary, en);
    label.textContent =
      summary.active.length === 0 && summary.interrupted.length === 0 && latestEv?.summary
        ? `${heading} · ${latestEv.summary.length > 28 ? `${latestEv.summary.slice(0, 27)}…` : latestEv.summary}`
        : heading;

    const chevron = document.createElement("span");
    chevron.className = "home-tasks-chevron";
    chevron.textContent = expanded ? "▴" : "▾";
    chevron.setAttribute("aria-hidden", "true");

    bar.append(dot, label, chevron);
    bar.addEventListener("click", () => {
      expanded = !expanded;
      render();
    });

    const nodes: HTMLElement[] = [bar];

    if (expanded) {
      const list = document.createElement("ul");
      list.className = "home-tasks-list";
      for (const run of summary.rows) {
        const li = document.createElement("li");
        li.className = `home-task-row is-${run.status}`;

        const main = document.createElement("button");
        main.type = "button";
        main.className = "home-task-main";
        main.title = en ? "Open in chat" : "在对话窗查看";
        main.addEventListener("click", () => {
          void islandOpenSession(run.id).catch(() => {});
        });

        const top = document.createElement("span");
        top.className = "home-task-top";

        const badge = document.createElement("span");
        badge.className = "home-task-runtime";
        badge.textContent = runtimeLabel(run.runtime);

        const state = document.createElement("span");
        state.className = `home-task-status is-${run.status}`;
        state.textContent = statusText(run.status, en);

        top.append(badge, state);
        const progress = planBadge(run);
        if (progress) {
          const planEl = document.createElement("span");
          planEl.className = "home-task-plan";
          planEl.textContent = progress;
          top.append(planEl);
        }

        const desc = document.createElement("span");
        desc.className = "home-task-title";
        desc.textContent = rowTitle(run, en);

        main.append(top, desc);
        li.append(main);

        // Node-pool tasks reuse chat sessions, but continuing them here would
        // send a local chat message. Keep their kind so every window still
        // projects them into the same chat.
        if (isTaskRunInterrupted(run) && run.kind === "chat" && run.runtime !== "node-pool") {
          const resume = document.createElement("button");
          resume.type = "button";
          resume.className = "home-task-resume";
          resume.disabled = resuming.has(run.id);
          resume.textContent = en ? "Continue" : "继续";
          resume.title = en
            ? "Open this chat and continue from where it stopped"
            : "打开该对话并从中断处继续";
          resume.addEventListener("click", (event) => {
            event.stopPropagation();
            if (resuming.has(run.id)) return;
            resuming.add(run.id);
            render();
            const text = buildResumePrompt(run, en ? "en" : "zh");
            void islandOpenSession(run.id)
              .catch(() => {})
              .then(() => emit(TASK_RUN_RESUME_EVENT, { sessionId: run.id, text }))
              .catch(() => {})
              .finally(() => {
                window.setTimeout(() => {
                  resuming.delete(run.id);
                  render();
                }, 1500);
              });
          });
          li.append(resume);
        }

        if (isTaskRunActive(run)) {
          const stop = document.createElement("button");
          stop.type = "button";
          stop.className = "home-task-stop";
          stop.disabled = stopping.has(run.id);
          stop.textContent = stopping.has(run.id)
            ? (en ? "Stopping…" : "停止中…")
            : (en ? "Stop" : "停止");
          stop.addEventListener("click", (event) => {
            event.stopPropagation();
            if (stopping.has(run.id)) return;
            stopping.add(run.id);
            render();
            void cancelTaskRun(run.id)
              .catch(() => false)
              .finally(() => {
                stopping.delete(run.id);
                render();
              });
          });
          li.append(stop);
        }

        list.append(li);
      }
      nodes.push(list);
    }

    root.replaceChildren(...nodes);
  }

  void subscribeTaskRuns((snapshot) => {
    runs = snapshot.runs;
    events = snapshot.events ?? [];
    render();
  });

  return {
    reloadLocale: render,
  };
}
