import { getLocale } from "../i18n";
import { steerPromptSession, type SteerReceipt } from "../ipc/chat";
import {
  consumeDrainIntent,
  enqueueFollowUp,
  followUpsFor,
  insertFollowUpsNow,
  markFollowUpsSteerState,
  takeFollowUps,
} from "./follow-queue";

export type SteerResult = "added" | "queued" | "restarted" | "idle";

export type SteerControllerDeps = {
  activeSessionId: () => string;
  activeTurnId: (chatSessionId: string) => string | null;
  targetIsRunning: (chatSessionId: string) => boolean;
  showAddedWords: (chatSessionId: string, text: string) => void;
  setStatus: (text: string, tone?: "ok" | "warn" | "error" | "muted") => void;
  refreshComposer: () => void;
  cancelPrompt: (chatSessionId: string) => Promise<boolean>;
  cancelAsk: () => Promise<void>;
};

export function steerQueuedMessage(): string {
  return getLocale() === "zh"
    ? "当前回合尚未就绪，插话已保留在队列中，等待注入。"
    : "Turn is not ready for mid-turn steer yet; kept in the queue for injection.";
}

export function steerUnsupportedMessage(): string {
  return getLocale() === "zh"
    ? "当前助手不支持运行中直接插话，将停止当前轮并接着发送。"
    : "This runtime does not support mid-turn steer; stopping the round to continue with your note.";
}

export function steerQueuedBadge(): string {
  return getLocale() === "zh" ? "等待注入" : "Waiting to inject";
}

export function normalizeSteerReceipt(raw: unknown, turnId?: string | null): SteerReceipt {
  if (raw === true) return { status: "accepted", turn_id: turnId ?? null };
  if (raw === false || !raw || typeof raw !== "object") {
    return { status: "unsupported", turn_id: turnId ?? null };
  }
  const obj = raw as Record<string, unknown>;
  const status = obj.status;
  if (status === "accepted" || status === "queued" || status === "unsupported") {
    return {
      status,
      turn_id: typeof obj.turn_id === "string" ? obj.turn_id : (turnId ?? null),
      reason: typeof obj.reason === "string" ? obj.reason : null,
    };
  }
  return { status: "unsupported", turn_id: turnId ?? null };
}

export async function requestTurnSteer(
  chatSessionId: string,
  text: string,
  turnId?: string | null,
): Promise<SteerReceipt> {
  try {
    const raw = await steerPromptSession(chatSessionId, text, turnId ?? null);
    return normalizeSteerReceipt(raw, turnId);
  } catch {
    return { status: "unsupported", turn_id: turnId ?? null, reason: "ipc_error" };
  }
}

export async function executeSteerAsk(
  deps: SteerControllerDeps,
  chatSessionId: string,
  text: string,
  opts?: { fromVoice?: boolean },
): Promise<SteerResult> {
  if (!deps.targetIsRunning(chatSessionId)) return "idle";
  const activeTurnId = deps.activeTurnId(chatSessionId);
  const receipt = await requestTurnSteer(chatSessionId, text, activeTurnId);
  if (receipt.status === "accepted") {
    deps.showAddedWords(chatSessionId, text);
    return "added";
  }
  if (receipt.status === "queued") {
    enqueueFollowUp(chatSessionId, {
      sessionId: chatSessionId,
      text,
      attachments: [],
      mentions: [],
      fromVoice: opts?.fromVoice,
      turnId: activeTurnId ?? undefined,
      steerState: "queued",
    });
    deps.setStatus(steerQueuedMessage(), "muted");
    deps.refreshComposer();
    return "queued";
  }
  if (!deps.targetIsRunning(chatSessionId)) return "idle";
  enqueueFollowUp(chatSessionId, {
    sessionId: chatSessionId,
    text,
    attachments: [],
    mentions: [],
    fromVoice: opts?.fromVoice,
    turnId: activeTurnId ?? undefined,
    steerState: "unsupported",
  });
  insertFollowUpsNow(chatSessionId);
  deps.setStatus(steerUnsupportedMessage(), "muted");
  deps.refreshComposer();
  // The queue goes out when the stopped turn has ended.
  await deps.cancelPrompt(chatSessionId).catch(() => false);
  return "restarted";
}

export async function executeInsertQueuedNow(deps: SteerControllerDeps): Promise<void> {
  const chatSessionId = deps.activeSessionId();
  const items = followUpsFor(chatSessionId);
  const plain = items.every(
    (item) =>
      item.text &&
      item.attachments.length === 0 &&
      item.mentions.length === 0 &&
      !item.verifyMcp &&
      !item.channelJobId &&
      !item.proactivePermission &&
      !item.backupFirst,
  );
  if (items.length > 0 && plain) {
    const text = items.map((item) => item.text).join("\n");
    const count = items.length;
    const activeTurnId = deps.activeTurnId(chatSessionId);
    const receipt = await requestTurnSteer(chatSessionId, text, activeTurnId);
    if (receipt.status === "accepted") {
      // More may have been typed while waiting; that stays in the queue.
      for (const item of takeFollowUps(chatSessionId).slice(count)) {
        enqueueFollowUp(chatSessionId, item);
      }
      consumeDrainIntent(chatSessionId);
      deps.showAddedWords(chatSessionId, text);
      deps.refreshComposer();
      return;
    }
    if (receipt.status === "queued") {
      markFollowUpsSteerState(chatSessionId, count, "queued", activeTurnId ?? undefined);
      consumeDrainIntent(chatSessionId);
      deps.setStatus(steerQueuedMessage(), "muted");
      deps.refreshComposer();
      return;
    }
    markFollowUpsSteerState(chatSessionId, count, "unsupported", activeTurnId ?? undefined);
    deps.setStatus(steerUnsupportedMessage(), "muted");
  }
  insertFollowUpsNow();
  await deps.cancelAsk();
}
