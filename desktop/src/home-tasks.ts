import { getLocale } from "./i18n";
import { cancelTaskRun, islandOpenSession } from "./ipc";
import { isTaskRunActive, subscribeTaskRuns, summarizeHomeTasks, type HomeTasksSummary } from "./task-runs-client";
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
  }
}

function summaryHeading(summary: HomeTasksSummary, en: boolean): string {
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

export function initHomeTasks() {
  const root = document.querySelector<HTMLElement>("#home-tasks");
  let runs: TaskRun[] = [];
  let expanded = false;
  const stopping = new Set<string>();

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
    else if (summary.active.length > 0) bar.classList.add("has-active");

    const dot = document.createElement("span");
    dot.className = "home-tasks-dot";
    dot.setAttribute("aria-hidden", "true");

    const label = document.createElement("span");
    label.className = "home-tasks-summary";
    label.textContent = summaryHeading(summary, en);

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
    render();
  });

  return {
    reloadLocale: render,
  };
}
