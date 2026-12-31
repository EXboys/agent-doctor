import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import type { PromptSessionEvent } from "../chat/types";
import { listPendingPlans } from "../chat/proactive/plan-store";
import { t } from "../i18n";
import { normalizePlanItems, type PlanStep } from "../plan";
import { publishIslandSnapshot } from "../ipc";
import {
  buildIslandRows,
  emptyIslandTrack,
  islandSnapshot,
  rememberIslandSent,
  reduceIslandTrack,
  type IslandLabels,
  type IslandProactiveHint,
  type IslandRow,
  type IslandSessionSource,
  type IslandTrack,
} from "./track";
import { islandLingerRich } from "./outcome";

const TYPING_MS = 1200;
const LINGER_MS = 6000;

function labels(): IslandLabels {
  return {
    idle: t("island.idle"),
    browser: t("island.browser"),
    working: t("island.stateWorking"),
    needsConfirm: t("island.needsConfirm"),
    needsReply: t("island.needsReply"),
    needsAnswer: t("island.needsAnswer"),
  };
}

let rememberSent: (text: string) => void = () => {};
let republish: () => void = () => {};

/** The chat list changed outside a turn. The island reads the store again. */
export function refreshIslandFeed(): void {
  republish();
}

/** The sentence the user just sent, so the island can show it before a reply arrives. */
export function noteIslandUserText(text: string): void {
  rememberSent(text);
}

/** Tell the top island what this conversation is doing. Ask window only. */
export function startIslandPublisher(
  prompt: HTMLTextAreaElement,
  readFeed?: () => { activeId: string; attentionId: string; sessions: IslandSessionSource[] },
): void {
  let track: IslandTrack = emptyIslandTrack();
  let typingUntil = 0;
  let publishTimer = 0;
  let typingTimer = 0;
  let lingerTimer = 0;
  let lingerUntil = 0;
  let sawWork = false;
  let livePlan: PlanStep[] | null = null;

  rememberSent = (text) => {
    track = rememberIslandSent(track, text);
    schedule();
  };

  const publishNow = () => {
    const composing = Date.now() < typingUntil;
    const working = track.active || Boolean(track.pending);
    if (working) {
      sawWork = true;
      lingerUntil = 0;
    } else if (sawWork) {
      sawWork = false;
      lingerUntil = Date.now() + LINGER_MS;
    }
    const lingering = Date.now() < lingerUntil;
    const feed = readFeed?.() ?? { activeId: "", attentionId: "", sessions: [] };
    const runningId = feed.attentionId || feed.activeId;
    const rows = buildIslandRows(
      feed.sessions,
      feed.activeId,
      { sent: track.sent, spoken: track.spoken },
      {
        // pending.sessionId is the agent's own id, not the conversation id the rows use.
        needsYouId: track.pending ? runningId || track.pending.sessionId : "",
        workingId: track.active && !track.pending ? runningId : "",
      },
    );
    if (livePlan && runningId) {
      const row = rows.find((item) => item.id === runningId);
      if (row) row.plan = livePlan.length ? livePlan : undefined;
    }
    const pendingPlans = listPendingPlans();
    const topPlan = pendingPlans[0];
    const totalProposals = pendingPlans.reduce((sum, p) => sum + p.proposals.length, 0);
    const proactive: IslandProactiveHint | undefined =
      topPlan && totalProposals > 0
        ? {
            count: totalProposals,
            title: t("island.proactivePill", { count: String(totalProposals) }),
            plan: {
              planId: topPlan.planId,
              date: topPlan.date,
              projectName: topPlan.projectName,
              proposals: topPlan.proposals.map((p) => ({
                proposalId: p.proposalId,
                title: p.title,
                reason: p.reason,
                category: p.category,
                expectedValue: p.expectedValue,
                permission: p.permission,
                riskLevel: p.riskLevel,
                riskNote: p.riskNote,
                hasDraft: Boolean(p.draftContent || p.draftSummary),
              })),
            },
          }
        : undefined;
    const snap = islandSnapshot(track, labels(), composing, rows, proactive);
    if (lingering && !working) {
      const currentRow: IslandRow | undefined = rows.find((item) => item.id === runningId);
      const linger = islandLingerRich(track, currentRow, {
        done: t("island.done"),
        failed: t("island.turnFailed"),
        stopped: t("island.turnStopped"),
      });
      snap.title = linger.title;
      snap.tone = linger.tone;
    }
    snap.lingering = lingering;
    void publishIslandSnapshot(snap).catch(() => {});
    window.clearTimeout(typingTimer);
    window.clearTimeout(lingerTimer);
    if (composing) {
      typingTimer = window.setTimeout(publishNow, Math.max(0, typingUntil - Date.now()) + 30);
    }
    if (lingering) {
      lingerTimer = window.setTimeout(publishNow, Math.max(0, lingerUntil - Date.now()) + 30);
    }
  };

  const schedule = () => {
    window.clearTimeout(publishTimer);
    publishTimer = window.setTimeout(publishNow, 40);
  };
  republish = schedule;

  const markTyping = () => {
    typingUntil = Date.now() + TYPING_MS;
    schedule();
  };

  prompt.addEventListener("input", markTyping);
  prompt.addEventListener("keydown", markTyping);
  prompt.addEventListener("compositionstart", markTyping);

  // The Tauri window handle can be missing — a page loaded outside the app, or
  // a window that was recreated under us. `getCurrentWebviewWindow()` throws
  // synchronously in that case, so the call has to sit inside a try: a throw
  // here would abort the whole page boot and take the transcript with it.
  try {
    void getCurrentWebviewWindow()
      .listen<PromptSessionEvent>("prompt-session-event", (event) => {
        if (event.payload.type === "plan") {
          livePlan = normalizePlanItems(event.payload.items);
        } else if (event.payload.type === "started") {
          livePlan = null;
        }
        track = reduceIslandTrack(track, event.payload);
        schedule();
      })
      .catch(() => {});
  } catch (error) {
    console.warn("island: prompt-session-event listener unavailable", error);
  }
  schedule();
}
