const STORAGE_KEY = "agent-doctor.chat.readingPosition.v1";

export type ReadingAnchor = {
  messageId: string;
  offset: number;
  pin: boolean;
};

type Store = Record<string, ReadingAnchor>;

function readStore(): Store {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return {};
    const parsed = JSON.parse(raw) as unknown;
    if (!parsed || typeof parsed !== "object") return {};
    return parsed as Store;
  } catch {
    return {};
  }
}

function writeStore(store: Store): void {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(store));
  } catch {
    /* quota */
  }
}

export function loadReadingAnchor(sessionId: string): ReadingAnchor | null {
  const item = readStore()[sessionId];
  if (!item || typeof item.messageId !== "string" || !item.messageId) return null;
  return {
    messageId: item.messageId,
    offset: Number(item.offset) || 0,
    pin: Boolean(item.pin),
  };
}

export function saveReadingAnchor(sessionId: string, anchor: ReadingAnchor): void {
  const store = readStore();
  store[sessionId] = anchor;
  writeStore(store);
}

export function forgetReadingAnchor(sessionId: string): void {
  const store = readStore();
  if (!(sessionId in store)) return;
  delete store[sessionId];
  writeStore(store);
}

export function captureReadingAnchor(log: HTMLElement): ReadingAnchor | null {
  const pin = log.dataset.pin !== "0";
  if (pin) return { messageId: "", offset: 0, pin: true };
  const logTop = log.getBoundingClientRect().top;
  const rows = log.querySelectorAll<HTMLElement>("[data-message-id]");
  for (const row of rows) {
    const box = row.getBoundingClientRect();
    if (box.bottom <= logTop + 4) continue;
    const messageId = row.dataset.messageId?.trim() ?? "";
    if (!messageId) continue;
    return { messageId, offset: box.top - logTop, pin: false };
  }
  return { messageId: "", offset: log.scrollTop, pin: false };
}

/**
 * Opening a chat restores the place saved when it was left.
 * Redrawing the chat already on screen keeps the place the reader has now:
 * a saved place from an earlier visit would yank a finished reply away.
 */
export function anchorForRepaint(opts: {
  keepPlace: boolean;
  pinned: boolean;
  live: ReadingAnchor | null;
  saved: ReadingAnchor | null;
}): ReadingAnchor | null {
  if (!opts.keepPlace) return opts.saved;
  if (opts.pinned) return { messageId: "", offset: 0, pin: true };
  return opts.live;
}

export function applyReadingAnchor(log: HTMLElement, anchor: ReadingAnchor): boolean {
  if (anchor.pin || !anchor.messageId) return false;
  const row = log.querySelector<HTMLElement>(`[data-message-id="${CSS.escape(anchor.messageId)}"]`);
  if (!row) return false;
  const logTop = log.getBoundingClientRect().top;
  const box = row.getBoundingClientRect();
  log.dataset.pin = "0";
  log.scrollTop += box.top - logTop - anchor.offset;
  return true;
}
