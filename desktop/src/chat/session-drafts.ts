import type { ChatAttachment } from "./types";
import { STORAGE_DRAFTS_KEY } from "./types";

export type SessionDraftMention = {
  kind: string;
  id: string;
  label: string;
  category?: string;
  pinned?: boolean;
  hint?: string;
};

export type SessionDraft = {
  text: string;
  attachments: ChatAttachment[];
  mentions: SessionDraftMention[];
};

type DraftMap = Record<string, SessionDraft>;

function emptyDraft(): SessionDraft {
  return { text: "", attachments: [], mentions: [] };
}

function isDraftEmpty(draft: SessionDraft): boolean {
  return !draft.text.trim() && draft.attachments.length === 0 && draft.mentions.length === 0;
}

function readDrafts(): DraftMap {
  try {
    const raw = localStorage.getItem(STORAGE_DRAFTS_KEY);
    if (!raw?.trim()) return {};
    const parsed = JSON.parse(raw) as unknown;
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return {};
    const out: DraftMap = {};
    for (const [id, value] of Object.entries(parsed as Record<string, unknown>)) {
      const draft = normalizeDraft(value);
      if (draft && !isDraftEmpty(draft)) out[id] = draft;
    }
    return out;
  } catch {
    return {};
  }
}

function writeDrafts(drafts: DraftMap): void {
  try {
    const ids = Object.keys(drafts);
    if (!ids.length) {
      localStorage.removeItem(STORAGE_DRAFTS_KEY);
      return;
    }
    localStorage.setItem(STORAGE_DRAFTS_KEY, JSON.stringify(drafts));
  } catch {
    /* quota — the composer still holds this visit's draft */
  }
}

function normalizeDraft(value: unknown): SessionDraft | null {
  if (!value || typeof value !== "object") return null;
  const row = value as Partial<SessionDraft>;
  const text = typeof row.text === "string" ? row.text : "";
  const attachments = Array.isArray(row.attachments)
    ? row.attachments.filter(isAttachment).map((item) => ({ ...item }))
    : [];
  const mentions = Array.isArray(row.mentions) ? row.mentions.filter(isMention).map((item) => ({ ...item })) : [];
  return { text, attachments, mentions };
}

function isAttachment(value: unknown): value is ChatAttachment {
  if (!value || typeof value !== "object") return false;
  const item = value as Partial<ChatAttachment>;
  return (
    typeof item.id === "string" &&
    typeof item.path === "string" &&
    typeof item.name === "string" &&
    (item.kind === "file" || item.kind === "image")
  );
}

function isMention(value: unknown): value is SessionDraftMention {
  if (!value || typeof value !== "object") return false;
  const item = value as Partial<SessionDraftMention>;
  return typeof item.kind === "string" && typeof item.id === "string" && typeof item.label === "string";
}

export function readSessionDraft(sessionId: string): SessionDraft {
  return readDrafts()[sessionId] ?? emptyDraft();
}

export function writeSessionDraft(sessionId: string, draft: SessionDraft): void {
  const drafts = readDrafts();
  if (isDraftEmpty(draft)) delete drafts[sessionId];
  else {
    drafts[sessionId] = {
      text: draft.text,
      attachments: draft.attachments.map((item) => ({ ...item })),
      mentions: draft.mentions.map((item) => ({ ...item })),
    };
  }
  writeDrafts(drafts);
}

export function clearSessionDraft(sessionId: string): void {
  const drafts = readDrafts();
  if (!(sessionId in drafts)) return;
  delete drafts[sessionId];
  writeDrafts(drafts);
}

export function appendSessionDraftAttachments(sessionId: string, attachments: ChatAttachment[]): void {
  if (!attachments.length) return;
  const draft = readSessionDraft(sessionId);
  const seen = new Set(draft.attachments.map((item) => item.path));
  for (const item of attachments) {
    if (seen.has(item.path)) continue;
    draft.attachments.push({ ...item });
    seen.add(item.path);
  }
  writeSessionDraft(sessionId, draft);
}
