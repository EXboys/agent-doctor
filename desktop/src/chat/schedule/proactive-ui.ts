/** Daily plan, autonomy, and proactive surfaces on the schedule page. */

import { listen } from "@tauri-apps/api/event";
import { channelSessionWaiting } from "../channel-ask";
import {
  proactiveMemoryPromptSection,
  summarizeRecentChatsForProactive,
} from "../proactive/memory";
import { knowledgePromptBlock } from "../knowledge-page";
import { deliverPendingPlanToPhone, flushDueQuietDeliveries } from "../proactive/orchestrator";
import { saveApprovedDirectDrafts } from "../proactive/approve";
import { isDirectDraftProposal } from "../proactive/memory-store";
import { refreshIslandFeed } from "../../island/publish";
import { buildProactivePrompt } from "../proactive/runner";
import { sessionWorkspaceName } from "../session-workspace";
import type { ChatSession } from "../types";
import {
  liveDuplexKeyStatus,
  liveDuplexSetMuted,
  liveDuplexStart,
  liveDuplexState,
  liveDuplexStop,
  proactiveDispatchPreview,
  proactiveGateCheck,
  teamupsChannelPref,
  teamupsChannelReply,
  teamupsChannelSetEnabled,
  teamupsCreateSchedule,
  teamupsDecideProactivePlan,
  teamupsProactivePlans,
  teamupsRunSchedule,
  teamupsSchedules,
  type LiveSnapshot,
} from "../../ipc";
import { openChatSettings } from "../settings-page";
import { DEFAULT_BRAIN_RUNTIME } from "../proactive/brain";
import {
  buildDispatchRequest,
  proposalCategoryToTaskKind,
  recordSessionDispatch,
  resolveSpecialistLabel,
} from "../proactive/dispatch-ledger";
import { ensureBrainConfig, paintRolesSection } from "./roles-ui";
import { getLocale, t } from "../../i18n";
import { liveCost, liveElapsed } from "../../live-copy";
import {
  closeSchedulePage,
  isSchedulePageOpen,
} from "../overlay-pages";
import { scheduleScenePreset } from "./prompts";
import { isChatRunning } from "../live-runs";
import {
  appendAutonomyCheck,
  applyAutonomyPreset,
  buildAutonomyPrinciplesPrompt,
  decideAutoTrigger,
  workspaceWatchShouldScan,
  defaultCharterForLocale,
  detectAutonomyPreset,
  formatAutonomyCheckSentence,
  loadAutonomyConfig,
  loadAutonomyLog,
  loadAutonomyState,
  recordAutonomyScan,
  saveAutonomyConfig,
  saveAutonomyLog,
  saveAutonomyState,
  type AutonomyCheckEntry,
  type AutonomyPreset,
} from "../proactive/autonomy";
import {
  applyDirectKnowledgeDraft,
  commitApprovedProposals,
  commitRejectedProposals,
  readProactiveLog,
} from "../proactive/memory-store";
import {
  applyPlanDecision,
  approvedProposalsToTasks,
  parseDailyPlanReply,
} from "../proactive/plan";
import {
  clearPendingPlan,
  listPendingPlans,
  removeProposalFromPendingPlan,
  savePendingPlan,
  syncProposalDecisionToCloud,
} from "../proactive/plan-store";
import type { DailyPlan, TaskProposal, TaskSpec } from "../proactive/types";
import {
  paintPendingPlans,
  type PlanCardDeps,
} from "../proactive/ui-plan-card";
import {
  openEl,
  gridEl,
} from "./dom";
import { scheduleState, RECOVER_KEY, SCENES_OPEN_KEY } from "./state";
import { paintFlowSections, selectProposalCard, selectSessionCard } from "./board";
import { useScene } from "./form";
import { friendlyScheduleError, hasDailyPlanSchedule, isDailyPlanSchedule, isScheduleWaiting, latestSessionInSelectedProject } from "./format";
import { ensureOwnClientInfo, findScheduleSession, openScheduleSession, paintSchedules } from "./manage";
import { openSchedule } from "./page";

export function planCardDeps(): PlanCardDeps {
  return {
    projectPathFor: (projectName) => {
      if (!projectName) return null;
      return scheduleState.deps.workspaceDoc()?.workspaces[projectName]?.path?.trim() || null;
    },
    planScheduled: hasDailyPlanSchedule(),
    onCreatePlan: () => useScene("plan"),
    onAskPlan: () => void askTodayPlan(),
    onOpenRun: () => openDailyPlanRun(),
    asking: scheduleState.planAskBusy,
    askNote: scheduleState.planAskNote,
    waitingChoice: dailyPlanWaitingChoice(),
    selectedProposalId:
      scheduleState.drawerSelection?.kind === "proposal" ? scheduleState.drawerSelection.proposal.proposalId : null,
    onSelectProposal: (proposal, plan) => {
      selectProposalCard(proposal, plan);
    },
    onApproved: (tasks, plan) => {
      if (tasks.length === 0) return;
      for (const id of plan.approvedIds) {
        scheduleState.dispatchedCloudProposals.add(`${plan.planId}:${id}`);
      }
      const doc = scheduleState.deps.workspaceDoc();
      const projectPath =
        plan.projectName && doc ? doc.workspaces[plan.projectName]?.path?.trim() || null : null;
      const approvedById = new Map(
        plan.proposals
          .filter((p) => plan.approvedIds.includes(p.proposalId))
          .map((p) => [`${plan.planId}:${p.proposalId}`, p]),
      );

      const directProposals: TaskProposal[] = [];
      const agentTasks: TaskSpec[] = [];
      for (const task of tasks) {
        const proposal = approvedById.get(task.id);
        if (proposal && isDirectDraftProposal(proposal)) {
          directProposals.push(proposal);
        } else {
          agentTasks.push(task);
        }
      }

      if (directProposals.length > 0) {
        void Promise.all(
          directProposals.map((proposal) =>
            applyDirectKnowledgeDraft({ projectPath, proposal }).catch(() => ({
              saved: false,
              path: "",
            })),
          ),
        ).then((results) => {
          const savedCount = results.filter((r) => r.saved).length;
          if (savedCount > 0 && agentTasks.length === 0) {
            scheduleState.deps.setStatus(
              t("chat.proactivePlanSavedDirect", { count: String(savedCount) }),
              "ok",
            );
          } else if (savedCount > 0) {
            scheduleState.deps.setStatus(
              t("chat.proactivePlanSavedAndStarted", {
                saved: String(savedCount),
                started: String(agentTasks.length),
              }),
              "ok",
            );
          }
        });
      }

      if (agentTasks.length === 0) return;
      const combined = agentTasks
        .map((task, idx) => `${idx + 1}. ${task.title}：${task.prompt}`)
        .join("\n");
      const firstProposal = approvedById.get(agentTasks[0].id);
      const taskKind = proposalCategoryToTaskKind(firstProposal?.category);

      if (scheduleState.deps.dispatchOneShotTask) {
        const dispatchPrompt = `请按顺序完成我确认的今日计划，并在结束后简要汇报结果：\n${combined}`;
        void proactiveDispatchPreview(
          buildDispatchRequest({
            taskId: `plan-${plan.planId}`,
            title: agentTasks.length === 1 ? agentTasks[0].title : t("chat.schedulePlan"),
            kind: taskKind,
            prompt: dispatchPrompt,
            projectPath,
            workspaceName: plan.projectName || null,
            preferredRuntime: null,
          }),
        )
          .catch(() => null)
          .then(async (decision) => {
            const sessionId = await scheduleState.deps.dispatchOneShotTask?.({
              prompt: dispatchPrompt,
              projectName: plan.projectName || "",
              runtime: decision?.runtime || "",
            });
            if (sessionId) {
              if (decision) {
                const roleLabel = resolveSpecialistLabel(
                  decision.slotId,
                  scheduleState.brainConfig?.specialists,
                );
                recordSessionDispatch(sessionId, taskKind, decision, roleLabel);
              }
              selectSessionCard(sessionId);
              paintPlans();
            }
          });
        return;
      }

      const target = latestSessionInSelectedProject(
        scheduleState.deps.activeSession(),
        scheduleState.deps.sessions(),
        scheduleState.deps.workspaceDoc(),
      );
      closeSchedulePage();
      scheduleState.deps.switchSession(target.id);
      scheduleState.deps.fillPrompt(`请按顺序完成我确认的今日计划，并在结束后简要汇报结果：\n${combined}`);
    },
    setStatus: (text, tone) => scheduleState.deps.setStatus(text, tone),
  };
}


export type ScheduleHintKind = "count" | "busy" | "waiting" | "dot" | "";

export function paintHint(hint: HTMLElement | null, kind: ScheduleHintKind, text: string): void {
  if (!hint) return;
  if (!kind) {
    hint.hidden = true;
    hint.textContent = "";
    delete hint.dataset.kind;
    return;
  }
  hint.hidden = false;
  hint.dataset.kind = kind;
  hint.textContent = kind === "count" ? text : "";
}



const TOAST_SEEN_KEY = "agent-doctor.proactive.toast-seen.v1";
const TOAST_AUTO_HIDE_MS = 8_000;
let proactiveToastTimer: number | null = null;

function readSeenToastPlanKey(): string {
  if (scheduleState.dismissedToastPlanKey) return scheduleState.dismissedToastPlanKey;
  try {
    if (typeof localStorage !== "undefined") {
      return localStorage.getItem(TOAST_SEEN_KEY) || "";
    }
  } catch {
    /* ignore */
  }
  return "";
}

function markToastPlanSeen(planKey: string): void {
  if (!planKey) return;
  scheduleState.dismissedToastPlanKey = planKey;
  try {
    if (typeof localStorage !== "undefined") {
      localStorage.setItem(TOAST_SEEN_KEY, planKey);
    }
  } catch {
    /* ignore */
  }
}

function clearProactiveToastTimer(): void {
  if (proactiveToastTimer !== null) {
    window.clearTimeout(proactiveToastTimer);
    proactiveToastTimer = null;
  }
}

function hideProactiveToast(markSeen = true): void {
  clearProactiveToastTimer();
  const toast = document.querySelector<HTMLElement>("#chat-proactive-toast");
  if (!toast) return;
  if (markSeen && toast.dataset.planKey) {
    markToastPlanSeen(toast.dataset.planKey);
  }
  toast.hidden = true;
}

function scheduleProactiveToastAutoHide(planKey: string): void {
  clearProactiveToastTimer();
  proactiveToastTimer = window.setTimeout(() => {
    proactiveToastTimer = null;
    markToastPlanSeen(planKey);
    const toast = document.querySelector<HTMLElement>("#chat-proactive-toast");
    if (toast) toast.hidden = true;
  }, TOAST_AUTO_HIDE_MS);
}

export function paintProactiveToast(pending: DailyPlan[], count: number): void {
  const toast = document.querySelector<HTMLElement>("#chat-proactive-toast");
  const textEl = document.querySelector<HTMLElement>("#chat-proactive-toast-text");
  const planKey = pending.map((p) => p.planId).join(",");

  if (count > 0 && planKey && planKey !== scheduleState.notifiedSystemPlanKey) {
    scheduleState.notifiedSystemPlanKey = planKey;
    if (
      typeof document !== "undefined" &&
      document.hidden &&
      typeof Notification !== "undefined" &&
      Notification.permission === "granted"
    ) {
      try {
        const notice = new Notification(t("chat.autonomyTitle"), {
          body: t("chat.proactiveToastReady", { count: String(count) }),
        });
        notice.onclick = () => {
          window.focus();
          openSchedule();
          notice.close();
        };
      } catch {
        /* ignore platform notification errors */
      }
    }
  }

  if (!toast || !textEl) return;
  const activeId = scheduleState.deps.activeSession?.()?.id;
  const chatBusy = Boolean(activeId && isChatRunning(activeId));
  const seenKey = readSeenToastPlanKey();
  const shouldShow =
    count > 0 &&
    !isSchedulePageOpen() &&
    !chatBusy &&
    Boolean(planKey) &&
    planKey !== seenKey;

  if (!shouldShow) {
    clearProactiveToastTimer();
    toast.hidden = true;
    return;
  }

  const alreadyShowingSame = !toast.hidden && toast.dataset.planKey === planKey;
  toast.dataset.planKey = planKey;
  textEl.textContent = t("chat.proactiveToastReady", { count: String(count) });
  toast.hidden = false;
  if (!alreadyShowingSame) {
    scheduleProactiveToastAutoHide(planKey);
  }
}

export function paintScheduleHint(): void {
  const button = openEl();
  const pending = listPendingPlans();
  const count = pending.reduce((sum, plan) => sum + plan.proposals.length, 0);
  const waiting = dailyPlanWaitingChoice();
  const active = count > 0 || scheduleState.planAskBusy || waiting;
  let label = t("chat.schedule");
  let kind: ScheduleHintKind = "";
  let text = "";
  if (count > 0) {
    kind = "count";
    text = String(count);
    label = t("chat.proactivePlanNavReady", { count: String(count) });
  } else if (waiting) {
    kind = "waiting";
    label = t("chat.proactivePlanAskWaitingChoice");
  } else if (scheduleState.planAskBusy) {
    kind = "busy";
    label = t("chat.proactivePlanAsking");
  }
  if (button) {
    button.classList.toggle("has-plan", active);
    paintHint(button.querySelector<HTMLElement>(".chat-schedule-hint"), kind, text);
    button.title = label;
    button.setAttribute("aria-label", label);
  }
  const collapsed = document.querySelector("#chat-shell")?.classList.contains("is-side-collapsed") ?? false;
  document.querySelectorAll<HTMLButtonElement>(".chat-side-expand").forEach((expand) => {
    const show = collapsed && active;
    expand.classList.toggle("has-plan", show);
    let hint = expand.querySelector<HTMLElement>(".chat-schedule-hint");
    if (!show) {
      hint?.remove();
      return;
    }
    if (!hint) {
      hint = document.createElement("span");
      hint.className = "chat-schedule-hint";
      hint.setAttribute("aria-hidden", "true");
      expand.append(hint);
    }
    paintHint(hint, kind || "dot", text);
  });
  paintProactiveToast(pending, count);
}

export function dailyPlanSession(): ChatSession | undefined {
  const schedule = scheduleState.schedulesCache.find(isDailyPlanSchedule);
  const remote = schedule ? findScheduleSession(schedule) : undefined;
  if (remote) return remote;
  if (scheduleState.localPlanSessionId) {
    return scheduleState.deps.sessions().find((item) => item.id === scheduleState.localPlanSessionId);
  }
  return undefined;
}

export function dailyPlanWaitingChoice(): boolean {
  const session = dailyPlanSession();
  return Boolean(session && channelSessionWaiting(session.id));
}

export function openDailyPlanRun(): void {
  const session = dailyPlanSession();
  if (!session) return;
  openScheduleSession(session);
}

export function recoverFinishedPlan(): void {
  if (listPendingPlans().length > 0) return;
  const schedule = scheduleState.schedulesCache.find(isDailyPlanSchedule);
  const remoteSession = schedule ? findScheduleSession(schedule) : undefined;
  const localSession =
    !remoteSession && scheduleState.localPlanSessionId
      ? scheduleState.deps.sessions().find((item) => item.id === scheduleState.localPlanSessionId)
      : undefined;
  const session = remoteSession ?? localSession;
  if (!session) return;
  if (isChatRunning(session.id) || channelSessionWaiting(session.id)) return;
  const last = [...session.messages]
    .reverse()
    .find((message) => message.role === "assistant" && message.content.trim());
  if (!last) return;
  const stamp = `${session.id}:${last.at}`;
  try {
    if (sessionStorage.getItem(RECOVER_KEY) === stamp) return;
  } catch {
    /* ignore */
  }
  const plan = parseDailyPlanReply({
    rawReply: last.content,
    planId: `plan-recover-${session.id}`,
    clientId: schedule?.client_id ?? scheduleState.ownClientId,
    computerName: schedule?.client_name ?? scheduleState.ownComputerName,
    projectName: session.workspaceName?.trim() || null,
    runtime: session.runtime ?? null,
    now: new Date(),
  });
  try {
    sessionStorage.setItem(RECOVER_KEY, stamp);
  } catch {
    /* ignore */
  }
  if (!plan) {
    if (!scheduleState.planAskBusy && !scheduleState.planAskNote) scheduleState.planAskNote = t("chat.proactivePlanAskEmpty");
    return;
  }
  const channelKey = remoteSession && schedule
    ? schedule.chat || `sched-${schedule.id}`
    : "local-daily-plan";
  savePendingPlan(channelKey, plan);
  scheduleState.planAskNote = "";
}


export function paintPlans(): void {
  recoverFinishedPlan();
  paintPendingPlans(planCardDeps());
  paintFlowSections();
  paintScheduleHint();
  refreshIslandFeed();
  void pushPendingPlansToPhone();
}

export function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => window.setTimeout(resolve, ms));
}

export async function runLocalTodayPlan(): Promise<boolean> {
  if (!scheduleState.deps.dispatchOneShotTask) return false;
  const locale = getLocale() === "en" ? "en" : "zh";
  const preset = scheduleScenePreset("plan");
  const active = scheduleState.deps.activeSession();
  const doc = scheduleState.deps.workspaceDoc();
  const projectName = sessionWorkspaceName(active, doc) || "";
  const projectPath = projectName && doc ? doc.workspaces[projectName]?.path?.trim() || null : null;
  await ensureBrainConfig();
  const runtime =
    scheduleState.brainConfig?.brainRuntime?.trim() ||
    scheduleState.deps.defaultModelPick?.().runtime ||
    active.runtime ||
    DEFAULT_BRAIN_RUNTIME;

  const spec: TaskSpec = {
    id: "local-daily-plan",
    title: t("chat.schedulePlan"),
    mode: "plan",
    prompt: preset.prompt,
    schedule: {
      kind: "once",
      freq: "once",
      hhmm: preset.hhmm,
      weekdays: "",
      tz: Intl.DateTimeFormat().resolvedOptions().timeZone || "Asia/Shanghai",
    },
    target: {
      clientId: scheduleState.ownClientId,
      projectName: projectName || null,
      runtime,
    },
    gate: { kind: "none" },
    permission: "readonly",
    notify: { enabled: false, channel: "none", respectQuietHours: false },
  };

  const logMarkdown = await readProactiveLog(projectPath).catch(() => "");
  const memorySection = proactiveMemoryPromptSection(logMarkdown);
  const autonomyCfg = loadAutonomyConfig(locale);
  const principlesSection = buildAutonomyPrinciplesPrompt(autonomyCfg);
  const recentChatsSection = summarizeRecentChatsForProactive(
    scheduleState.deps.sessions().map((s) => ({
      title: s.title,
      projectName: sessionWorkspaceName(s, doc),
      updatedAt: s.updatedAt,
      channelKey: s.channelKey,
      messages: s.messages,
    })),
    projectName || null,
  );
  const knowledgeIndex = await knowledgePromptBlock(projectName || null).catch(() => "");
  const contextSection = [recentChatsSection, knowledgeIndex].filter(Boolean).join("\n\n");
  const prompt = buildProactivePrompt({
    spec,
    memorySection,
    contextSection,
    principlesSection,
    trustLevel: autonomyCfg.trustLevel,
  });

  const sessionId = await scheduleState.deps.dispatchOneShotTask({
    prompt,
    projectName,
    runtime,
    permission: "readonly",
  });
  if (!sessionId) {
    scheduleState.planAskNote = t("chat.proactivePlanAskFailed");
    return false;
  }
  scheduleState.localPlanSessionId = sessionId;

  const started = Date.now();
  while (Date.now() - started < 12 * 60_000) {
    recoverFinishedPlan();
    if (listPendingPlans().length > 0) {
      scheduleState.planAskNote = "";
      return true;
    }
    const session = scheduleState.deps.sessions().find((item) => item.id === sessionId);
    const waiting = Boolean(session && channelSessionWaiting(session.id));
    const running = Boolean(session && isChatRunning(session.id));
    if (waiting) {
      scheduleState.planAskNote = t("chat.proactivePlanAskWaitingChoice");
      return true;
    }
    if (session && !running && Date.now() - started > 2500) break;
    await sleep(800);
  }
  recoverFinishedPlan();
  if (listPendingPlans().length > 0) {
    scheduleState.planAskNote = "";
    return true;
  }
  scheduleState.planAskNote = t("chat.proactivePlanAskEmpty");
  return true;
}

export async function askTodayPlan(): Promise<void> {
  if (scheduleState.planAskBusy) return;
  scheduleState.planAskNote = "";
  scheduleState.planAskBusy = true;
  paintPlans();
  try {
    const pref = await teamupsChannelPref().catch(() => null);
    if (pref) {
      scheduleState.channelSignedIn = pref.signed_in;
      scheduleState.channelEnabled = pref.enabled;
      if (pref.client_id?.trim()) scheduleState.ownClientId = pref.client_id.trim();
      if (pref.computer_name?.trim()) scheduleState.ownComputerName = pref.computer_name.trim();
    }
    if (scheduleState.channelSignedIn !== true) {
      if (scheduleState.deps.dispatchOneShotTask) {
        await runLocalTodayPlan();
        return;
      }
      scheduleState.planAskNote = t("chat.proactivePlanAskSignIn");
      openSchedule();
      return;
    }
    if (!scheduleState.channelEnabled) {
      await teamupsChannelSetEnabled(true);
      scheduleState.channelEnabled = true;
    }
    await ensureOwnClientInfo();
    const latest = await teamupsSchedules();
    scheduleState.schedulesCache = latest;
    scheduleState.schedulesLoaded = true;
    let schedule = latest.find(isDailyPlanSchedule);
    if (!schedule) {
      const preset = scheduleScenePreset("plan");
      const tz = Intl.DateTimeFormat().resolvedOptions().timeZone || "Asia/Shanghai";
      schedule = await teamupsCreateSchedule({
        prompt: preset.prompt,
        freq: preset.freq,
        hhmm: preset.hhmm,
        weekdays: preset.weekdays.join(","),
        tz,
        client_id: scheduleState.ownClientId,
        ...(scheduleState.ownComputerName ? { client_name: scheduleState.ownComputerName } : {}),
      });
      scheduleState.schedulesCache = [...scheduleState.schedulesCache, schedule];
      paintSchedules();
    }
    await teamupsRunSchedule(schedule.id);
    const started = Date.now();
    while (Date.now() - started < 12 * 60_000) {
      recoverFinishedPlan();
      if (listPendingPlans().length > 0) {
        scheduleState.planAskNote = "";
        return;
      }
      const session = findScheduleSession(schedule);
      const waiting = Boolean(session && channelSessionWaiting(session.id));
      const running = Boolean(session && isChatRunning(session.id));
      if (waiting) {
        scheduleState.planAskNote = t("chat.proactivePlanAskWaitingChoice");
        return;
      }
      if (session && !running && Date.now() - started > 2500) break;
      await sleep(800);
    }
    recoverFinishedPlan();
    if (listPendingPlans().length > 0) {
      scheduleState.planAskNote = "";
      return;
    }
    scheduleState.planAskNote = t("chat.proactivePlanAskEmpty");
  } catch (error) {
    scheduleState.planAskNote = friendlyScheduleError(error, "chat.proactivePlanAskFailed");
    scheduleState.deps.setStatus(scheduleState.planAskNote, "warn");
  } finally {
    scheduleState.planAskBusy = false;
    paintPlans();
    if (isSchedulePageOpen()) paintSchedules();
  }
}


export function loadScenesPref(): boolean | null {
  try {
    const raw = localStorage.getItem(SCENES_OPEN_KEY);
    if (raw === "1") return true;
    if (raw === "0") return false;
  } catch {
    /* ignore storage errors */
  }
  return null;
}

export function saveScenesPref(open: boolean): void {
  try {
    localStorage.setItem(SCENES_OPEN_KEY, open ? "1" : "0");
  } catch {
    /* ignore storage errors */
  }
}

export function syncScenesSection(): void {
  const wrap = document.querySelector<HTMLElement>("#chat-schedules-scenes");
  const toggle = document.querySelector<HTMLButtonElement>("#chat-schedules-scenes-toggle");
  const grid = gridEl();
  const label = document.querySelector<HTMLElement>("#chat-schedules-scenes-toggle-label");
  if (!wrap || !toggle || !grid) return;

  if (scheduleState.scenesManualOpen === null && scheduleState.scenesSessionDefault === null && scheduleState.schedulesLoaded) {
    scheduleState.scenesSessionDefault = scheduleState.schedulesCache.length === 0;
  }
  const shouldOpen =
    scheduleState.scenesManualOpen !== null
      ? scheduleState.scenesManualOpen
      : (scheduleState.scenesSessionDefault ?? scheduleState.schedulesCache.length === 0);
  wrap.classList.toggle("is-collapsed", !shouldOpen);
  grid.hidden = !shouldOpen;
  toggle.setAttribute("aria-expanded", shouldOpen ? "true" : "false");
  if (label) {
    const zh = getLocale() !== "en";
    label.textContent = shouldOpen ? (zh ? "收起" : "Hide") : zh ? "展开模板" : "Templates";
  }
}

export function activeWorkspacePath(): string | null {
  try {
    const active = scheduleState.deps.activeSession();
    const doc = scheduleState.deps.workspaceDoc();
    const name = sessionWorkspaceName(active, doc);
    if (!name || !doc) return null;
    return doc.workspaces[name]?.path?.trim() || null;
  } catch {
    return null;
  }
}

export function fitAutonomyTextareas(): void {
  for (const id of [
    "#chat-autonomy-worldview",
    "#chat-autonomy-values",
    "#chat-autonomy-conduct",
  ]) {
    const el = document.querySelector<HTMLTextAreaElement>(id);
    if (!el) continue;
    el.style.height = "auto";
    if (el.scrollHeight > 0) {
      el.style.height = `${el.scrollHeight + 2}px`;
    }
  }
}

export function paintAutonomyCard(): void {
  const card = document.querySelector<HTMLElement>("#chat-autonomy-card");
  if (!card) return;
  const locale = getLocale() === "en" ? "en" : "zh";
  const cfg = loadAutonomyConfig(locale);
  card.classList.toggle("is-on", cfg.enabled);

  const badge = document.querySelector<HTMLElement>("#chat-autonomy-badge");
  if (badge) {
    badge.textContent = cfg.enabled ? t("chat.autonomyOnBadge") : t("chat.autonomyOffBadge");
  }
  const summary = document.querySelector<HTMLElement>("#chat-autonomy-summary");
  if (summary) {
    const latest = loadAutonomyLog().find((entry) => entry.reason !== "disabled");
    summary.textContent =
      cfg.enabled && latest
        ? formatAutonomyCheckSentence(latest, locale === "zh")
        : cfg.enabled
          ? t("chat.autonomyOnSummary")
          : t("chat.autonomyOffSummary");
  }
  paintAutonomyLog(locale === "zh");
  const toggle = document.querySelector<HTMLButtonElement>("#chat-autonomy-toggle");
  if (toggle) {
    toggle.setAttribute("aria-checked", cfg.enabled ? "true" : "false");
  }

  const activePreset = detectAutonomyPreset(cfg);
  document.querySelectorAll<HTMLButtonElement>("[data-autonomy-preset]").forEach((btn) => {
    const matched = btn.dataset.autonomyPreset === activePreset;
    btn.classList.toggle("is-on", matched);
    btn.setAttribute("aria-checked", matched ? "true" : "false");
  });
  document.querySelectorAll<HTMLButtonElement>("[data-autonomy-trust]").forEach((btn) => {
    const matched = btn.dataset.autonomyTrust === cfg.trustLevel;
    btn.classList.toggle("is-on", matched);
    btn.setAttribute("aria-checked", matched ? "true" : "false");
  });

  const dailyBox = document.querySelector<HTMLInputElement>("#chat-autonomy-trigger-daily");
  if (dailyBox) dailyBox.checked = cfg.triggers.dailyFirstActive;
  const wsBox = document.querySelector<HTMLInputElement>("#chat-autonomy-trigger-workspace");
  if (wsBox) wsBox.checked = cfg.triggers.workspaceChanges;
  const quietBox = document.querySelector<HTMLInputElement>("#chat-autonomy-quiet");
  if (quietBox) quietBox.checked = cfg.quietHours.enabled;
  const worldviewEl = document.querySelector<HTMLTextAreaElement>("#chat-autonomy-worldview");
  if (worldviewEl && document.activeElement !== worldviewEl) {
    worldviewEl.value = cfg.charter.worldview.join("\n");
  }
  const valuesEl = document.querySelector<HTMLTextAreaElement>("#chat-autonomy-values");
  if (valuesEl && document.activeElement !== valuesEl) {
    valuesEl.value = cfg.charter.values.join("\n");
  }
  const conductEl = document.querySelector<HTMLTextAreaElement>("#chat-autonomy-conduct");
  if (conductEl && document.activeElement !== conductEl) {
    conductEl.value = cfg.charter.conduct.join("\n");
  }
  const noteEl = document.querySelector<HTMLInputElement>("#chat-autonomy-note");
  if (noteEl && document.activeElement !== noteEl) {
    noteEl.value = cfg.customNote;
  }
  paintRolesSection();
  fitAutonomyTextareas();
}

export function paintAutonomyLog(zh: boolean): void {
  const list = document.querySelector<HTMLElement>("#chat-autonomy-log-list");
  const empty = document.querySelector<HTMLElement>("#chat-autonomy-log-empty");
  if (!list) return;
  const entries = loadAutonomyLog();
  list.replaceChildren();
  list.hidden = entries.length === 0;
  if (empty) empty.hidden = entries.length > 0;
  for (const entry of entries) {
    const item = document.createElement("li");
    item.textContent = formatAutonomyCheckSentence(entry, zh);
    list.append(item);
  }
}

export function noteAutonomyCheck(entry: AutonomyCheckEntry): void {
  saveAutonomyLog(appendAutonomyCheck(loadAutonomyLog(), entry));
  paintAutonomyCard();
}

export function bindAutonomyControls(): void {
  const toggle = document.querySelector<HTMLButtonElement>("#chat-autonomy-toggle");
  const saveBtn = document.querySelector<HTMLButtonElement>("#chat-autonomy-save");
  const resetBtn = document.querySelector<HTMLButtonElement>("#chat-autonomy-reset");

  for (const id of [
    "#chat-autonomy-worldview",
    "#chat-autonomy-values",
    "#chat-autonomy-conduct",
  ]) {
    document.querySelector<HTMLTextAreaElement>(id)?.addEventListener("input", () => {
      fitAutonomyTextareas();
    });
  }

  document.querySelector<HTMLDetailsElement>("#chat-autonomy-advanced")?.addEventListener("toggle", () => {
    window.requestAnimationFrame(() => fitAutonomyTextareas());
  });

  document.querySelectorAll<HTMLButtonElement>("[data-autonomy-preset]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const preset = btn.dataset.autonomyPreset as AutonomyPreset | undefined;
      if (preset !== "quiet" && preset !== "daily" && preset !== "watchful") return;
      const locale = getLocale() === "en" ? "en" : "zh";
      const next = applyAutonomyPreset(loadAutonomyConfig(locale), preset);
      saveAutonomyConfig(next);
      paintAutonomyCard();
      scheduleState.deps.setStatus(t("chat.autonomySaved"), "ok");
      if (next.enabled) {
        void evaluateAutonomyTriggers();
      }
    });
  });

  document.querySelectorAll<HTMLButtonElement>("[data-autonomy-trust]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const trust = btn.dataset.autonomyTrust;
      if (trust !== "propose_only" && trust !== "draft_ready") return;
      const locale = getLocale() === "en" ? "en" : "zh";
      const current = loadAutonomyConfig(locale);
      saveAutonomyConfig({ ...current, trustLevel: trust });
      paintAutonomyCard();
      scheduleState.deps.setStatus(
        trust === "draft_ready"
          ? locale === "en"
            ? "Draft-ready mode enabled."
            : "已切换为「先备草稿，一键采纳」模式。"
          : locale === "en"
            ? "Propose-only mode enabled."
            : "已切换为「只提建议」模式。",
        "ok",
      );
    });
  });

  const toastEl = document.querySelector<HTMLElement>("#chat-proactive-toast");
  toastEl?.addEventListener("mouseenter", () => {
    clearProactiveToastTimer();
  });
  toastEl?.addEventListener("mouseleave", () => {
    if (!toastEl.hidden && toastEl.dataset.planKey) {
      scheduleProactiveToastAutoHide(toastEl.dataset.planKey);
    }
  });

  document.querySelector<HTMLButtonElement>("#chat-proactive-toast-open")?.addEventListener("click", () => {
    hideProactiveToast(true);
    openSchedule();
  });

  document.querySelector<HTMLButtonElement>("#chat-proactive-toast-dismiss")?.addEventListener("click", () => {
    hideProactiveToast(true);
  });

  document.querySelector<HTMLTextAreaElement>("#chat-prompt")?.addEventListener("input", () => {
    const toast = document.querySelector<HTMLElement>("#chat-proactive-toast");
    if (toast && !toast.hidden) {
      hideProactiveToast(true);
    }
  });

  toggle?.addEventListener("click", () => {
    const locale = getLocale() === "en" ? "en" : "zh";
    const cfg = loadAutonomyConfig(locale);
    cfg.enabled = !cfg.enabled;
    saveAutonomyConfig(cfg);
    paintAutonomyCard();
    scheduleState.deps.setStatus(
      cfg.enabled ? t("chat.autonomyTurnedOn") : t("chat.autonomyTurnedOff"),
      cfg.enabled ? "ok" : "muted",
    );
    if (cfg.enabled) {
      void evaluateAutonomyTriggers();
    }
  });

  const voiceBtn = document.querySelector<HTMLButtonElement>("#chat-autonomy-voice-btn");
  const voiceLabel = document.querySelector<HTMLElement>("#chat-autonomy-voice-label");
  const voiceStatus = document.querySelector<HTMLElement>("#chat-autonomy-voice-status");
  const voicePhase = document.querySelector<HTMLElement>("#chat-autonomy-voice-phase");
  const voiceMeta = document.querySelector<HTMLElement>("#chat-autonomy-voice-meta");
  const voiceCaption = document.querySelector<HTMLElement>("#chat-autonomy-voice-caption");
  const voiceMute = document.querySelector<HTMLButtonElement>("#chat-autonomy-voice-mute");
  if (voiceBtn) {
    let duplexActive = false;
    let duplexConnecting = false;
    let duplexBusy = false;
    let lastSnap: LiveSnapshot | null = null;

    const paintVoiceBtn = (snap?: LiveSnapshot | null) => {
      if (snap) {
        lastSnap = snap;
        duplexActive = Boolean(snap.active);
        duplexConnecting = Boolean(snap.active && snap.phase === "connecting");
      }
      const on = duplexActive || duplexConnecting;
      voiceBtn.classList.toggle("is-live", on);
      voiceBtn.setAttribute("aria-pressed", on ? "true" : "false");
      const label = duplexConnecting
        ? t("chat.autonomyVoiceConnecting")
        : duplexActive
          ? t("chat.autonomyVoiceStop")
          : t("chat.autonomyVoiceStart");
      if (voiceLabel) voiceLabel.textContent = label;
      voiceBtn.title = label;
      voiceBtn.setAttribute("aria-label", label);
      if (!voiceStatus) return;
      if (!on) {
        voiceStatus.hidden = true;
        return;
      }
      voiceStatus.hidden = false;
      const phase = duplexConnecting || !lastSnap ? "connecting" : lastSnap.phase;
      const muted = Boolean(lastSnap?.muted);
      voiceStatus.dataset.phase = phase;
      voiceStatus.dataset.muted = muted ? "true" : "false";
      const level = Math.min(1, Math.max(0.15, (lastSnap?.micRms ?? 0) * 14));
      voiceStatus.style.setProperty("--voice-level", level.toFixed(2));

      if (voiceMeta) {
        const metaParts = lastSnap && phase !== "connecting"
          ? [liveElapsed(lastSnap.elapsedSecs), liveCost(lastSnap)].filter(Boolean)
          : [];
        voiceMeta.textContent = metaParts.join(" · ");
      }
      if (voiceMute) {
        voiceMute.hidden = phase === "connecting";
        voiceMute.classList.toggle("is-muted", muted);
        voiceMute.setAttribute("aria-pressed", muted ? "true" : "false");
        voiceMute.textContent = muted ? t("island.liveDuplexUnmute") : t("island.liveDuplexMute");
      }

      let phaseText = t("chat.autonomyVoicePhaseListening");
      let captionText = t("chat.autonomyVoiceListening");
      let isPlaceholder = true;

      if (phase === "connecting") {
        phaseText = t("chat.autonomyVoiceConnecting");
        captionText = t("chat.liveDuplexStatusConnecting");
      } else if (phase === "reconnecting") {
        phaseText = t("live.reconnecting");
        captionText = t("live.reconnecting");
      } else if (muted) {
        phaseText = t("island.liveDuplexUnmute");
        captionText = t("chat.autonomyVoiceMutedHint");
      } else if (phase === "speaking") {
        phaseText = t("chat.autonomyVoicePhaseSpeaking");
        const reply = lastSnap?.assistantTranscript.trim() || "";
        if (reply) {
          captionText = reply;
          isPlaceholder = false;
        } else {
          captionText = t("chat.autonomyVoiceSpeaking");
        }
      } else if (phase === "interrupted") {
        phaseText = t("island.liveDuplexInterrupted");
        captionText = t("chat.liveDuplexStatusInterrupted");
      } else {
        const heard = lastSnap?.userTranscript.trim() || "";
        if (heard) {
          captionText = t("chat.autonomyVoiceHeard", { text: heard });
          isPlaceholder = false;
        }
      }

      if (voicePhase) voicePhase.textContent = phaseText;
      if (voiceCaption) {
        voiceCaption.textContent = captionText;
        voiceCaption.classList.toggle("is-placeholder", isPlaceholder);
      }
    };

    voiceMute?.addEventListener("click", () => {
      if (!lastSnap?.active) return;
      void liveDuplexSetMuted(!lastSnap.muted)
        .then((snap) => paintVoiceBtn(snap))
        .catch(() => {});
    });

    voiceBtn.addEventListener("click", () => {
      if (duplexBusy) return;
      duplexBusy = true;
      void (async () => {
        try {
          if (duplexActive || duplexConnecting) {
            const snap = await liveDuplexStop();
            paintVoiceBtn(snap);
            return;
          }
          const keys = await liveDuplexKeyStatus().catch(() => null);
          const hasKey = Boolean(keys && (keys.doubao || keys.qwen || keys.gemini || keys.openai));
          if (!hasKey) {
            scheduleState.deps.setStatus(t("chat.autonomyVoiceNeedsKey"), "warn");
            openChatSettings("voice", "live");
            return;
          }
          duplexConnecting = true;
          paintVoiceBtn();
          const snap = await liveDuplexStart();
          paintVoiceBtn(snap);
        } catch (err) {
          duplexActive = false;
          duplexConnecting = false;
          paintVoiceBtn();
          scheduleState.deps.setStatus(
            err instanceof Error ? err.message : t("chat.hostedFailed"),
            "error",
          );
        } finally {
          duplexBusy = false;
        }
      })();
    });

    void liveDuplexState()
      .then((snap) => paintVoiceBtn(snap))
      .catch(() => {});
    void listen<LiveSnapshot>("live-duplex-state", (event) => {
      paintVoiceBtn(event.payload);
    }).catch(() => {});
  }

  resetBtn?.addEventListener("click", () => {
    const locale = getLocale() === "en" ? "en" : "zh";
    const fresh = defaultCharterForLocale(locale);
    const worldviewEl = document.querySelector<HTMLTextAreaElement>("#chat-autonomy-worldview");
    const valuesEl = document.querySelector<HTMLTextAreaElement>("#chat-autonomy-values");
    const conductEl = document.querySelector<HTMLTextAreaElement>("#chat-autonomy-conduct");
    if (worldviewEl) worldviewEl.value = fresh.worldview.join("\n");
    if (valuesEl) valuesEl.value = fresh.values.join("\n");
    if (conductEl) conductEl.value = fresh.conduct.join("\n");
    fitAutonomyTextareas();
  });

  saveBtn?.addEventListener("click", () => {
    const locale = getLocale() === "en" ? "en" : "zh";
    const cfg = loadAutonomyConfig(locale);
    const fresh = defaultCharterForLocale(locale);
    const dailyBox = document.querySelector<HTMLInputElement>("#chat-autonomy-trigger-daily");
    const wsBox = document.querySelector<HTMLInputElement>("#chat-autonomy-trigger-workspace");
    const quietBox = document.querySelector<HTMLInputElement>("#chat-autonomy-quiet");
    const worldviewEl = document.querySelector<HTMLTextAreaElement>("#chat-autonomy-worldview");
    const valuesEl = document.querySelector<HTMLTextAreaElement>("#chat-autonomy-values");
    const conductEl = document.querySelector<HTMLTextAreaElement>("#chat-autonomy-conduct");
    const noteEl = document.querySelector<HTMLInputElement>("#chat-autonomy-note");

    const splitLines = (raw: string | undefined, fallback: string[]) => {
      const list = (raw || "")
        .split(/\r?\n/)
        .map((line) => line.trim())
        .filter(Boolean);
      return list.length > 0 ? list : fallback;
    };

    cfg.triggers.dailyFirstActive = dailyBox ? dailyBox.checked : cfg.triggers.dailyFirstActive;
    cfg.triggers.workspaceChanges = wsBox ? wsBox.checked : cfg.triggers.workspaceChanges;
    cfg.quietHours.enabled = quietBox ? quietBox.checked : cfg.quietHours.enabled;
    cfg.charter = {
      worldview: splitLines(worldviewEl?.value, fresh.worldview),
      values: splitLines(valuesEl?.value, fresh.values),
      conduct: splitLines(conductEl?.value, fresh.conduct),
    };
    cfg.customNote = (noteEl?.value || "").trim();
    saveAutonomyConfig(cfg);
    paintAutonomyCard();
    scheduleState.deps.setStatus(t("chat.autonomySaved"), "ok");
    if (cfg.enabled) {
      void evaluateAutonomyTriggers();
    }
  });
}

export async function evaluateAutonomyTriggers(): Promise<void> {
  if (scheduleState.autonomyEvaluating || scheduleState.planAskBusy) return;
  const locale = getLocale() === "en" ? "en" : "zh";
  const cfg = loadAutonomyConfig(locale);
  const now = new Date();
  if (!cfg.enabled) {
    noteAutonomyCheck({ atMs: now.getTime(), kind: "look", reason: "disabled" });
    return;
  }
  if (scheduleState.channelSignedIn === false && !scheduleState.deps.dispatchOneShotTask) {
    noteAutonomyCheck({ atMs: now.getTime(), kind: "look", reason: "not_signed_in" });
    return;
  }

  scheduleState.autonomyEvaluating = true;
  try {
    const state = loadAutonomyState();
    const hasPendingPlan = listPendingPlans().length > 0;

    let decision = decideAutoTrigger({
      config: cfg,
      state,
      now,
      hasPendingPlan,
      busy: scheduleState.planAskBusy,
      workspaceChanged: false,
    });

    if (!decision.shouldRun && decision.reason === "idle" && cfg.triggers.workspaceChanges) {
      const wsPath = activeWorkspacePath();
      if (!wsPath) {
        noteAutonomyCheck({ atMs: now.getTime(), kind: "look", reason: "no_project" });
        return;
      }
      const signal = await proactiveGateCheck({
        taskId: "autonomy-workspace-watch",
        kind: "git_diff",
        workspacePath: wsPath,
      }).catch(() => null);
      if (signal && workspaceWatchShouldScan(signal)) {
        decision = decideAutoTrigger({
          config: cfg,
          state,
          now,
          hasPendingPlan,
          busy: scheduleState.planAskBusy,
          workspaceChanged: true,
        });
      } else {
        noteAutonomyCheck({
          atMs: now.getTime(),
          kind: "look",
          reason: signal?.reason === "first_run" ? "baseline" : "unchanged",
        });
        return;
      }
    }

    if (!decision.shouldRun) {
      const reason =
        decision.reason === "quiet_hours"
          ? "quiet_hours"
          : decision.reason === "daily_limit_reached"
            ? "daily_limit_reached"
            : decision.reason === "pending_plan_exists"
              ? "pending_plan"
              : decision.reason === "workspace_cooldown"
                ? "workspace_cooldown"
                : decision.reason === "busy"
                  ? "busy"
                  : "already_today";
      noteAutonomyCheck({ atMs: now.getTime(), kind: "look", reason });
      return;
    }

    noteAutonomyCheck({
      atMs: now.getTime(),
      kind: "scan",
      reason: decision.trigger === "daily_first_active" ? "scan_daily" : "scan_workspace",
    });
    const nextState = recordAutonomyScan(state, decision.trigger, now);
    saveAutonomyState(nextState);
    if (decision.trigger === "daily_first_active") {
      const wsPath = activeWorkspacePath();
      if (wsPath) {
        // Remember the project as it looks during the morning look, so the
        // same uncommitted work is not treated as a new change a minute later.
        await proactiveGateCheck({
          taskId: "autonomy-workspace-watch",
          kind: "git_diff",
          workspacePath: wsPath,
        }).catch(() => null);
      }
    }
    await askTodayPlan();
    const finishedAt = Date.now();
    if (listPendingPlans().length > 0) {
      noteAutonomyCheck({ atMs: finishedAt, kind: "scan", reason: "scan_ok" });
    } else if (scheduleState.planAskNote === t("chat.proactivePlanAskEmpty")) {
      noteAutonomyCheck({ atMs: finishedAt, kind: "scan", reason: "scan_empty" });
    } else if (scheduleState.planAskNote === t("chat.proactivePlanAskWaitingChoice")) {
      noteAutonomyCheck({ atMs: finishedAt, kind: "look", reason: "pending_plan" });
    } else if (scheduleState.planAskNote) {
      noteAutonomyCheck({
        atMs: finishedAt,
        kind: "scan",
        reason: "scan_failed",
        detail: scheduleState.planAskNote,
      });
    } else {
      noteAutonomyCheck({ atMs: finishedAt, kind: "scan", reason: "scan_empty" });
    }
  } finally {
    scheduleState.autonomyEvaluating = false;
  }
}


export async function syncCloudProactivePlans(): Promise<void> {
  if (scheduleState.cloudPlanSyncInFlight) return;
  scheduleState.cloudPlanSyncInFlight = true;
  try {
    const plans = await teamupsProactivePlans();
    let changed = false;
    for (const plan of plans) {
      const targetsThisPc = !plan.clientId || !scheduleState.ownClientId || plan.clientId === scheduleState.ownClientId;
      for (const proposal of plan.proposals) {
        const key = `${plan.id}:${proposal.proposalId}`;
        if (proposal.status === "rejected") {
          if (removeProposalFromPendingPlan(plan.id, proposal.proposalId)) {
            changed = true;
          }
          continue;
        }
        if (proposal.status !== "approved" || !targetsThisPc) continue;
        if (scheduleState.dispatchedCloudProposals.has(key)) continue;
        scheduleState.dispatchedCloudProposals.add(key);

        void teamupsDecideProactivePlan(plan.id, proposal.proposalId, "dispatched").catch(() => {});
        const localPlan = listPendingPlans().find((item) => item.planId === plan.id);
        const localProposal = localPlan?.proposals.find((item) => item.proposalId === proposal.proposalId);
        if (removeProposalFromPendingPlan(plan.id, proposal.proposalId)) {
          changed = true;
        }
        const projectPath = planCardDeps().projectPathFor(plan.projectName || null);
        if (localPlan && localProposal && isDirectDraftProposal(localProposal)) {
          void saveApprovedDirectDrafts({
            projectPath,
            plan: {
              ...localPlan,
              status: "decided",
              approvedIds: [localProposal.proposalId],
              rejectedIds: [],
            },
          }).then((savedCount) => {
            if (savedCount > 0) {
              scheduleState.deps.setStatus(
                t("chat.proactivePlanSavedDirect", { count: String(savedCount) }),
                "ok",
              );
            }
            paintPlans();
            if (isSchedulePageOpen()) paintSchedules();
          });
          continue;
        }
        if (scheduleState.deps.dispatchOneShotTask) {
          const runPrompt = proposal.draftContent
            ? `请直接按我确认采纳的以下草稿落地执行，不需要重新调研；完成后用一句话说明结果：\n\n${proposal.draftContent}`
            : proposal.prompt;
          const taskKind = proposalCategoryToTaskKind(localProposal?.category);
          void proactiveDispatchPreview(
            buildDispatchRequest({
              taskId: `cloud-${plan.id}-${proposal.proposalId}`,
              title: proposal.title,
              kind: taskKind,
              prompt: runPrompt,
              projectPath,
              workspaceName: plan.projectName || null,
              preferredRuntime: plan.runtime?.trim() || null,
            }),
          )
            .catch(() => null)
            .then(async (decision) => {
              const sessionId = await scheduleState.deps.dispatchOneShotTask?.({
                prompt: runPrompt,
                projectName: plan.projectName || "",
                runtime: decision?.runtime || plan.runtime || "",
              });
              if (sessionId && decision) {
                const roleLabel = resolveSpecialistLabel(
                  decision.slotId,
                  scheduleState.brainConfig?.specialists,
                );
                recordSessionDispatch(sessionId, taskKind, decision, roleLabel);
              }
              scheduleState.deps.setStatus(
                getLocale() === "zh"
                  ? `已按手机/网页确认开始执行：${proposal.title}`
                  : `Started remotely approved task: ${proposal.title}`,
                "ok",
              );
              paintPlans();
              if (isSchedulePageOpen()) paintSchedules();
            })
            .catch(() => {});
        }
      }
    }
    if (changed) {
      paintPlans();
      if (isSchedulePageOpen()) paintSchedules();
    }
  } catch {
    /* Offline or signed out — skip silently. */
  } finally {
    scheduleState.cloudPlanSyncInFlight = false;
  }
}

async function ensureChannelReady(): Promise<boolean> {
  if (scheduleState.channelSignedIn === true && scheduleState.channelEnabled) return true;
  const pref = await teamupsChannelPref().catch(() => null);
  if (!pref) return scheduleState.channelSignedIn === true && scheduleState.channelEnabled;
  scheduleState.channelSignedIn = pref.signed_in;
  scheduleState.channelEnabled = pref.enabled;
  if (pref.client_id?.trim()) scheduleState.ownClientId = pref.client_id.trim();
  if (pref.computer_name?.trim()) scheduleState.ownComputerName = pref.computer_name.trim();
  return pref.signed_in && pref.enabled;
}

let phonePlanPushBusy = false;

export async function pushPendingPlansToPhone(): Promise<void> {
  if (phonePlanPushBusy) return;
  const pending = listPendingPlans();
  if (pending.length === 0) return;
  phonePlanPushBusy = true;
  try {
    const ready = await ensureChannelReady();
    if (!ready) return;
    for (const plan of pending) {
      await deliverPendingPlanToPhone({
        plan,
        sessions: scheduleState.deps.sessions(),
        channelReady: true,
        send: async (jobId, text, chat) => {
          await teamupsChannelReply(jobId, text, true, true, undefined, chat);
        },
      });
    }
  } finally {
    phonePlanPushBusy = false;
  }
}

export async function flushQuietQueueIfDue(): Promise<void> {
  if (scheduleState.channelSignedIn === false) return;
  const zh = getLocale() !== "en";
  await flushDueQuietDeliveries({
    zh,
    send: async (digest) => {
      const jobId = `quiet-${Date.now()}`;
      const chat = digest.channelKey === "default" ? "" : digest.channelKey;
      await teamupsChannelReply(jobId, digest.text, true, true, undefined, chat);
    },
  }).catch(() => {});
}

export function bindIslandProactiveEvents(): void {
  void listen<{
    planId?: string;
    action?: "approve" | "skip";
    proposalIds?: string[];
  }>("island-proactive-decision", (event) => {
    const planId = event.payload?.planId?.trim() ?? "";
    const action = event.payload?.action;
    if (!planId || (action !== "approve" && action !== "skip")) return;
    const plan = listPendingPlans().find((item) => item.planId === planId);
    if (!plan) {
      paintPlans();
      return;
    }
    const now = new Date();
    const allIds = plan.proposals.map((p) => p.proposalId);
    const approvedIds =
      action === "approve"
        ? (event.payload?.proposalIds?.length ? event.payload.proposalIds : allIds)
        : [];
    const rejectedIds = allIds.filter((id) => !approvedIds.includes(id));
    const applied = applyPlanDecision(plan, {
      planId: plan.planId,
      approvedIds,
      rejectedIds,
      decidedVia: "desktop",
      decidedAtMs: now.getTime(),
    });
    clearPendingPlan("", plan.planId);
    if (!applied.accepted) {
      paintPlans();
      return;
    }
    const projectPath = planCardDeps().projectPathFor(plan.projectName);
    if (applied.plan.approvedIds.length > 0) {
      void commitApprovedProposals({
        projectPath,
        plan: applied.plan,
        now,
      }).catch(() => {});
    }
    if (applied.plan.rejectedIds.length > 0) {
      void commitRejectedProposals({
        projectPath,
        plan: applied.plan,
        now,
      }).catch(() => {});
    }
    if (action === "skip") {
      for (const id of applied.plan.rejectedIds) {
        syncProposalDecisionToCloud(plan.planId, id, "reject");
      }
      scheduleState.deps.setStatus(t("chat.proactivePlanSkipped"), "muted");
    } else {
      for (const id of applied.plan.approvedIds) {
        syncProposalDecisionToCloud(plan.planId, id, "dispatched");
      }
      for (const id of applied.plan.rejectedIds) {
        syncProposalDecisionToCloud(plan.planId, id, "reject");
      }
      const hhmm = `${String(now.getHours()).padStart(2, "0")}:${String(now.getMinutes()).padStart(2, "0")}`;
      const tz = Intl.DateTimeFormat().resolvedOptions().timeZone || "Asia/Shanghai";
      const tasks = approvedProposalsToTasks(applied.plan, tz, hhmm);
      planCardDeps().onApproved(tasks, applied.plan);
      scheduleState.deps.setStatus(t("chat.proactivePlanStarted", { count: String(tasks.length) }), "ok");
    }
    paintPlans();
    if (isSchedulePageOpen()) paintSchedules();
  }).catch(() => {});

  void listen("island-open-schedule", () => {
    openSchedule();
    void import("@tauri-apps/api/webviewWindow")
      .then(async ({ getCurrentWebviewWindow }) => {
        const win = getCurrentWebviewWindow();
        await win.show().catch(() => {});
        await win.unminimize().catch(() => {});
        await win.setFocus().catch(() => {});
      })
      .catch(() => {});
  }).catch(() => {});
}

export function startPlanWatch(): void {
  if (scheduleState.planWatchStarted) return;
  scheduleState.planWatchStarted = true;
  bindIslandProactiveEvents();
  let last = "";
  window.setInterval(() => {
    const pending = listPendingPlans();
    if (pending.length > 0 && scheduleState.planAskNote) scheduleState.planAskNote = "";
    const collapsed = document.querySelector("#chat-shell")?.classList.contains("is-side-collapsed") ? "1" : "0";
    const flowSig = scheduleState.schedulesCache
      .map((s) => {
        const m = findScheduleSession(s);
        if (!m) return `${s.id}:0`;
        const r = isChatRunning(m.id) ? "r" : "";
        const w = isScheduleWaiting(m.id) ? "w" : "";
        return `${s.id}:${r}${w}:${m.updatedAt}`;
      })
      .join(",");
    const key = `${pending.map((plan) => plan.planId).join(",")}|${scheduleState.planAskBusy}|${scheduleState.planAskNote}|${dailyPlanWaitingChoice()}|${collapsed}|${flowSig}`;
    if (key === last) return;
    last = key;
    paintPlans();
    if (isSchedulePageOpen()) paintSchedules();
  }, 1200);

  window.setTimeout(() => {
    void evaluateAutonomyTriggers();
    void syncCloudProactivePlans();
    void flushQuietQueueIfDue();
  }, 8000);
  window.setInterval(() => {
    void evaluateAutonomyTriggers();
    void flushQuietQueueIfDue();
  }, 60_000);
  window.setInterval(() => {
    void syncCloudProactivePlans();
  }, 20_000);
}

export function refreshProactiveSurfaces(): void {
  recoverFinishedPlan();
  if (listPendingPlans().length === 0 && !dailyPlanWaitingChoice() && !scheduleState.planAskBusy) {
    const session = dailyPlanSession();
    if (session && !isChatRunning(session.id)) {
      scheduleState.planAskNote = scheduleState.planAskNote || t("chat.proactivePlanAskEmpty");
    }
  }
  paintPlans();
}
