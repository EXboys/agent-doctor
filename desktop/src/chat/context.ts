import { getLocale } from "../i18n";
import { splitToolActivity } from "./format";
import type { PictureTurn } from "./picture-route";
import type { ChatAttachment, ChatMessage, ChatSession } from "./types";
import { MAX_CONTEXT_MESSAGES } from "./types";

const STOPPED_STEP_CHARS = 160;
const STOPPED_MAX_STEPS = 20;
const STOPPED_REPLY_CHARS = 1200;

function clip(text: string, max: number): string {
  return text.length > max ? `${text.slice(0, max)}…` : text;
}

/**
 * What the stopped turn already did. Without it a follow-up like “continue”
 * reaches a model that never saw the tool work, so it starts over.
 */
export function stoppedTurnNote(session: ChatSession, withReply: boolean): string {
  const status = session.interrupted?.status;
  if (!status) return "";
  const userAt = session.messages.flatMap((m, i) => (m.role === "user" ? [i] : []));
  if (userAt.length < 2) return "";
  const turn = session.messages.slice(userAt[userAt.length - 2] + 1, userAt[userAt.length - 1]);

  const steps = turn
    .filter((m) => m.role === "tool" && m.content.trim())
    .map((m) => {
      const { summary, detail } = splitToolActivity(m.content);
      const name = summary.replace(/[….\s]+$/, "");
      const firstDetail = detail.split("\n")[0]?.trim() ?? "";
      return clip(firstDetail ? `${name}: ${firstDetail}` : name, STOPPED_STEP_CHARS);
    });
  const reply = withReply
    ? turn
        .filter((m) => m.role === "assistant")
        .map((m) => m.content.trim())
        .filter(Boolean)
        .join("\n\n")
    : "";
  if (steps.length === 0 && !reply) return "";

  const why =
    status === "timed_out"
      ? "it went too long without any progress and was stopped"
      : status === "cancelled"
        ? "the user stopped it"
        : "it hit an error";
  const parts = [`The previous turn did not finish: ${why}.`];
  if (steps.length > 0) {
    const kept = steps.slice(-STOPPED_MAX_STEPS);
    const skipped = steps.length - kept.length;
    const lines = kept.map((step) => `- ${step}`).join("\n");
    parts.push(
      `Steps it already took${skipped > 0 ? ` (last ${kept.length} of ${steps.length})` : ""}:\n${lines}`,
    );
  }
  if (reply) {
    const tail = reply.length > STOPPED_REPLY_CHARS ? `…${reply.slice(-STOPPED_REPLY_CHARS)}` : reply;
    parts.push(`What it had written before it stopped:\n${tail}`);
  }
  parts.push(
    "If the user asks to continue, pick up where it stopped. Check the current state first, " +
      "keep the work already done, and do not start the task over. " +
      "If a step was cut off mid-way, redo only that step. " +
      "If a long command caused the stop, run it in a way that prints progress or finishes sooner.",
  );
  return parts.join("\n\n");
}

export type ImageReading = {
  name: string;
  text: string;
};

export function attachmentSummary(attachments: ChatAttachment[] | undefined): string {
  if (!attachments?.length) return "";
  return attachments.map((item) => `- ${item.name}`).join("\n");
}

export function imageReadingBlock(
  readings: ImageReading[] | undefined,
  picturesAttached = false,
): string {
  const useful = (readings ?? []).filter((item) => item.text.trim());
  if (useful.length === 0) return "";
  const body = useful
    .map((item) => `--- ${item.name} ---\n${item.text.trim()}`)
    .join("\n\n");
  const lead = picturesAttached
    ? "Text read on this computer from the user's pictures:\n\n"
    : "The user attached pictures. The current model may not see images. " +
      "Text already read from those pictures on this computer:\n\n";
  return lead + body;
}

/** This turn's attachments as the model should understand them. */
export function turnAttachmentBlock(
  attachments: ChatAttachment[],
  pictures?: PictureTurn,
): string {
  const parts: string[] = [];
  const files = pictures ? attachments.filter((item) => item.kind !== "image") : attachments;
  if (pictures?.sentNames.length) {
    parts.push(
      `The user attached ${pictures.sentNames.length === 1 ? "a picture" : "pictures"} to this message ` +
        `(${pictures.sentNames.join(", ")}). They are included in this message: look at them directly. ` +
        "Do not search the disk for them.",
    );
  }
  const pictureText = imageReadingBlock(pictures?.readings, Boolean(pictures?.sentNames.length));
  if (pictureText) parts.push(pictureText);
  if (pictures?.unseenNames.length) {
    parts.push(
      `The user also attached pictures you cannot see, and no words were found in them ` +
        `(${pictures.unseenNames.join(", ")}). In one short sentence, tell the user you cannot see ` +
        "these pictures and suggest switching to an assistant that can see pictures. " +
        "Do not search the disk for them.",
    );
  }
  if (files.length > 0) {
    parts.push(
      "Attached local files for this turn — read them directly with your file tools before answering:\n" +
        files.map((item) => `- ${item.name}: ${item.path}`).join("\n"),
    );
  }
  return parts.join("\n\n");
}

export function buildPromptWithHistory(
  userText: string,
  attachments: ChatAttachment[],
  session: ChatSession,
  pictures?: PictureTurn,
  history: "auto" | "full" | "turn" = "auto",
): string {
  const useChinese = getLocale() === "zh" || /[\u3400-\u9fff]/.test(userText);
  const responseStyle =
    "Response style: answer the user directly and concisely. For direct questions, lead with the result. " +
    (attachments.length > 0
      ? "The user attached files to this message — read the attached files first before answering. "
      : "Answer the user's message first. Do not list the directory, read files, search memory, or run commands unless that message asks about the project, a file, or a change. ") +
    "For multi-step investigations or edits, write a brief 1–2 sentence stage summary at the start of each phase " +
    "or when sharing a key intermediate finding before running the next batch of tools, so the user can follow the phases. " +
    "Do not narrate individual tool calls one by one, hidden reasoning, retries, or permission prompts. Do not repeat the request." +
    (useChinese
      ? " Reply in Simplified Chinese. If this runtime exposes visible thinking or reasoning text, that visible text must also be in Simplified Chinese; do not output English thinking."
      : "");
  // Native resume already carries thread history — only send this turn.
  // "full" always includes the transcript. "turn" is this sentence alone.
  const nativeResume =
    history === "turn" || (history === "auto" && Boolean(session.runtimeThreadId?.trim()));
  if (nativeResume) {
    const parts: string[] = [responseStyle];
    // A killed turn may not have saved its last words in the native thread.
    const stopped = stoppedTurnNote(session, true);
    if (stopped) parts.push(stopped);
    const attached = turnAttachmentBlock(attachments, pictures);
    if (attached) parts.push(attached);
    parts.push(userText);
    return parts.join("\n\n");
  }

  const prior = session.messages
    .filter((m) => m.role === "user" || m.role === "assistant")
    .filter((m) => m.content.trim() || m.attachments?.length)
    .slice(0, -1)
    .slice(-MAX_CONTEXT_MESSAGES);

  const parts: string[] = [responseStyle];
  if (prior.length > 0) {
    const transcript = prior
      .map((m) => {
        const body = m.content.trim() || "(attachments only)";
        const files = attachmentSummary(m.attachments);
        return files
          ? `${m.role === "user" ? "User" : "Assistant"}: ${body}\nAttachments:\n${files}`
          : `${m.role === "user" ? "User" : "Assistant"}: ${body}`;
      })
      .join("\n\n");
    parts.push(`Conversation so far:\n\n${transcript}`);
  }
  const stopped = stoppedTurnNote(session, false);
  if (stopped) parts.push(stopped);

  const attached = turnAttachmentBlock(attachments, pictures);
  if (attached) parts.push(attached);

  parts.push(`User: ${userText}\n\nAssistant:`);
  return parts.join("\n\n");
}

const RESUME_FALLBACK_CHARS = 8000;

/**
 * Recent turns kept aside for a resume that fails. The live prompt stays
 * turn-only while the old thread is still expected to answer.
 */
export function buildResumeFallback(session: ChatSession): string | null {
  const prior = session.messages
    .filter((m) => m.role === "user" || m.role === "assistant")
    .filter((m) => m.content.trim() || m.attachments?.length)
    .slice(0, -1)
    .slice(-MAX_CONTEXT_MESSAGES);
  if (prior.length === 0) return null;
  const transcript = prior
    .map((m) => {
      const body = m.content.trim() || "(attachments only)";
      const files = attachmentSummary(m.attachments);
      return files
        ? `${m.role === "user" ? "User" : "Assistant"}: ${body}\nAttachments:\n${files}`
        : `${m.role === "user" ? "User" : "Assistant"}: ${body}`;
    })
    .join("\n\n");
  const text = `Conversation so far:\n\n${transcript}`;
  if (text.length <= RESUME_FALLBACK_CHARS) return text;
  return text.slice(text.length - RESUME_FALLBACK_CHARS);
}

/**
 * Built-in agent prompt: the full transcript, then this sentence alone.
 * The lengths are UTF-8 bytes. The model sees only one side — the parked
 * tool transcript when this chat is still in memory, otherwise the full text.
 */
export function buildDoctorPrompt(
  userText: string,
  attachments: ChatAttachment[],
  session: ChatSession,
  pictures?: PictureTurn,
): string {
  const full = buildPromptWithHistory(userText, attachments, session, pictures, "full");
  const current = buildPromptWithHistory(userText, attachments, session, pictures, "turn");
  const bytes = new TextEncoder();
  return `${full}\n[[ad-current:${bytes.encode(current).length}:${bytes.encode(full).length}]]\n${current}`;
}

/** Rough token estimate — CJK denser than ASCII. */
export function estimateTokens(text: string): number {
  let cjk = 0;
  let other = 0;
  for (const ch of text) {
    if ((ch.codePointAt(0) ?? 0) > 0xff) cjk += 1;
    else other += 1;
  }
  return Math.max(1, Math.ceil(cjk / 1.5 + other / 4));
}

export function contextWindowKnown(model: string | null | undefined): boolean {
  return contextLimitForModel(model) !== null;
}

export function contextLimitForModel(model: string | null | undefined): number | null {
  const m = (model ?? "").toLowerCase();
  if (!m) return null;
  // Long-context families first.
  if (m.includes("gemini") || m.includes("[1m]") || m.includes("-1m") || m.includes("gpt-4.1")) {
    return 1_000_000;
  }
  if (m.includes("haiku") || m.includes("sonnet") || m.includes("opus") || m.includes("claude")) {
    return 200_000;
  }
  if (
    m.includes("glm-5") ||
    m.includes("glm-4.5") ||
    m.includes("glm-4.6") ||
    m.includes("glm-4.7") ||
    m.includes("gpt-5") ||
    m.includes("o1") ||
    m.includes("o3") ||
    m.includes("o4-mini")
  ) {
    return 200_000;
  }
  // DeepSeek / Qwen / other OpenAI-compatible chat models are typically ~128K.
  if (
    m.includes("deepseek") ||
    m.includes("qwen") ||
    m.includes("kimi") ||
    m.includes("moonshot") ||
    m.includes("glm") ||
    m.includes("minimax") ||
    m.includes("gpt-4o") ||
    m.includes("gpt-4-turbo") ||
    m.includes("grok") ||
    m.includes("doubao")
  ) {
    return 128_000;
  }
  return null;
}

export function sessionContextText(session: ChatSession, draft = ""): string {
  const chunks: string[] = [];
  for (const message of session.messages) {
    if (message.role !== "user" && message.role !== "assistant" && message.role !== "meta") {
      continue;
    }
    if (message.log) continue;
    if (message.content.trim()) chunks.push(message.content);
    if (message.attachments?.length) {
      chunks.push(message.attachments.map((a) => a.name).join("\n"));
    }
  }
  const trimmedDraft = draft.trim();
  if (trimmedDraft) chunks.push(trimmedDraft);
  return chunks.join("\n");
}

/**
 * Token estimate without materializing the whole transcript: count per
 * message and sum. sessionContextText's join allocated a megabyte-scale
 * string on every meter update - a swap-thrash trigger on tight machines.
 * The ratio (CJK/1.5, other/4) matches estimateTokens.
 */
function countTokensIn(text: string): number {
  let cjk = 0;
  let other = 0;
  for (let i = 0; i < text.length; i += 1) {
    const code = text.charCodeAt(i);
    if (code >= 0xd800 && code <= 0xdbff) {
      const next = text.charCodeAt(i + 1);
      const point =
        next >= 0xdc00 && next <= 0xdfff ? ((code - 0xd800) << 10) + (next - 0xdc00) + 0x10000 : code;
      if (point > 0xff) cjk += 1;
      else other += 1;
      if (next >= 0xdc00 && next <= 0xdfff) i += 1;
      continue;
    }
    if (code > 0xff) cjk += 1;
    else other += 1;
  }
  return Math.ceil(cjk / 1.5 + other / 4);
}

const messageTokens = new WeakMap<ChatMessage, { content: string; tokens: number }>();

function tokensForMessage(message: ChatMessage): number {
  const content = message.content;
  const hit = messageTokens.get(message);
  if (hit && hit.content === content) return hit.tokens;
  const tokens = content.trim() ? countTokensIn(content) : 0;
  messageTokens.set(message, { content, tokens });
  return tokens;
}

export function estimateSessionTokens(session: ChatSession, draft = ""): number {
  let tokens = 0;
  for (const message of session.messages) {
    if (message.role !== "user" && message.role !== "assistant" && message.role !== "meta") {
      continue;
    }
    if (message.log) continue;
    tokens += tokensForMessage(message);
    if (message.attachments?.length) {
      tokens += countTokensIn(message.attachments.map((a) => a.name).join("\n"));
    }
  }
  const trimmedDraft = draft.trim();
  if (trimmedDraft) tokens += countTokensIn(trimmedDraft);
  return Math.max(1, tokens);
}

export type ContextBreakdown = {
  messages: number;
  tools: number;
  system: number;
  attachments: number;
};

export type ContextUsageSnapshot = {
  pct: number;
  exactPct: number;
  estimated: boolean;
  tokens: number;
  limit: number | null;
  breakdown: ContextBreakdown;
};

function estimateSessionBreakdown(session: ChatSession, draft = ""): ContextBreakdown {
  let messages = 0;
  let tools = 0;
  let system = 0;
  let attachments = 0;
  for (const message of session.messages) {
    if (message.log) continue;
    if (message.role === "user" || message.role === "assistant") {
      messages += tokensForMessage(message);
      if (message.attachments?.length) {
        attachments += countTokensIn(message.attachments.map((a) => a.name).join("\n"));
      }
    } else if (message.role === "tool") {
      tools += tokensForMessage(message);
    } else if (message.role === "meta") {
      system += tokensForMessage(message);
    }
  }
  const trimmedDraft = draft.trim();
  if (trimmedDraft) attachments += countTokensIn(trimmedDraft);
  return { messages, tools, system, attachments };
}

export function measuredContextTokens(usage: {
  input?: number;
  cache_read?: number;
  cache_write?: number;
}): number {
  return Math.max(0, (usage.input ?? 0) + (usage.cache_read ?? 0) + (usage.cache_write ?? 0));
}

export function contextUsageSnapshot(
  session: ChatSession,
  draft = "",
  model: string | null | undefined,
): ContextUsageSnapshot {
  const last = session.lastContextUsage;
  const measuredModel = (last?.model ?? "").trim();
  const currentModel = (model ?? "").trim();
  const sameModel = !measuredModel || !currentModel || measuredModel === currentModel;
  const measured = last?.measured && sameModel ? last.tokens : 0;
  const draftText = draft.trim();
  const reportedLimit =
    sameModel && last?.limit != null && Number.isFinite(last.limit) && last.limit > 0
      ? last.limit
      : null;
  const limit = reportedLimit ?? contextLimitForModel(model);
  const breakdown = estimateSessionBreakdown(session, draft);
  const localSum =
    breakdown.messages + breakdown.tools + breakdown.system + breakdown.attachments;

  let tokens = 0;
  let estimated = true;
  if (measured > 0 && (currentModel !== "" || reportedLimit !== null)) {
    tokens = measured;
    estimated = false;
    if (draftText) {
      tokens += countTokensIn(draftText);
      estimated = true;
    }
    if (tokens > localSum) {
      breakdown.system += tokens - localSum;
    }
  } else {
    tokens = localSum;
  }
  if (tokens <= 0) {
    return {
      pct: 0,
      exactPct: 0,
      estimated,
      tokens: 0,
      limit,
      breakdown: { messages: 0, tools: 0, system: 0, attachments: 0 },
    };
  }
  if (limit === null) {
    return {
      pct: 0,
      exactPct: 0,
      estimated: estimated || measured <= 0,
      tokens,
      limit: null,
      breakdown,
    };
  }
  const rawPct = Math.min(100, (tokens / Math.max(limit, 1)) * 100);
  const exactPct = Math.round(rawPct * 10) / 10;
  const pct = Math.min(100, Math.round(rawPct));
  return { pct: Math.max(1, pct), exactPct, estimated, tokens, limit, breakdown };
}

export function contextUsagePercent(
  session: ChatSession,
  draft = "",
  model: string | null | undefined,
): number {
  return contextUsageSnapshot(session, draft, model).pct;
}
