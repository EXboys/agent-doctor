import { findWorkspacePath, type WorkspaceMatch } from "../ipc";
import type { ChatMessage, ToolStep } from "./types";

let rootOf: () => string = () => "";
type CachedLookup = { match: WorkspaceMatch | null; at: number; failed: boolean };
const settled = new Map<string, CachedLookup>();
const pending = new Map<string, Promise<WorkspaceMatch | null>>();
/** Lookups that began before a retry may have run before the file was created. */
const staleLookups = new Set<string>();

/** A missing file may appear a moment later. A failed lookup can be tried again. */
export const FILE_LINK_MISS_MS = 2000;

export function fileLinkMissExpired(cachedAt: number, now: number): boolean {
  return now - cachedAt >= FILE_LINK_MISS_MS;
}

/** How many path lookups may be in flight. Each one can walk a project tree. */
const MAX_IN_FLIGHT = 2;

type LinkJob = { root: string; query: string; code: HTMLElement };
const queue: LinkJob[] = [];
let inFlight = 0;
let pumpScheduled = false;

export function setFileLinkRoot(getRoot: () => string): void {
  rootOf = getRoot;
}

export function fileLinkRoot(): string {
  return rootOf().trim();
}

const FILE_EXTENSIONS = new Set([
  "ts", "tsx", "mts", "cts", "js", "mjs", "cjs", "jsx", "json", "jsonc", "jsonl",
  "md", "mdx", "txt", "log", "pdf", "doc", "docx", "rtf", "xls", "xlsx", "xlsm",
  "csv", "tsv", "ppt", "pptx", "png", "jpg", "jpeg", "gif", "webp", "svg", "ico",
  "bmp", "avif", "heic", "mp3", "wav", "m4a", "ogg", "flac", "mp4", "mov", "webm",
  "mkv", "zip", "tar", "gz", "tgz", "7z", "rar", "dmg", "pkg", "rs", "py", "go",
  "java", "kt", "kts", "swift", "c", "h", "cpp", "cc", "hpp", "cs", "rb", "php",
  "sql", "sh", "bash", "zsh", "fish", "ps1", "yaml", "yml", "toml", "ini", "cfg",
  "conf", "env", "lock", "html", "htm", "css", "scss", "less", "vue", "svelte",
  "xml", "plist", "proto", "graphql", "wasm", "db", "sqlite", "ipynb", "lua",
  "dart", "zig", "mdc",
]);

function fileExtension(name: string): string {
  const dot = name.lastIndexOf(".");
  if (dot <= 0 || dot === name.length - 1) return "";
  return name.slice(dot + 1).toLowerCase();
}

/** `console.log` and `res.json` are code, not files. `package.json` is a file. */
const CODE_RECEIVERS = new Set([
  "console", "math", "window", "document", "json", "object", "array", "string",
  "number", "promise", "process", "module", "exports", "res", "req", "response",
  "request", "err", "error", "data", "result", "deps", "this", "self", "event",
]);

/**
 * `digest.mjs`, `logs/a.md`, `.daily-digest`, `~/x/y.json`.
 * Not `console.log`, `chatState.store`, `yes/no`, or `x1/56ms`.
 */
export function looksLikeFileMention(text: string): boolean {
  const value = text.trim();
  if (!value || value.length > 240 || /[\n<>|*?`()[\]{};=,"']/.test(value)) return false;
  if (/^https?:\/\//i.test(value)) return false;
  if (/^\w+\/\d/.test(value)) return false;
  const last = value.replace(/\/+$/, "").split("/").pop() ?? "";
  const ext = fileExtension(last);
  const receiver = last.slice(0, Math.max(0, last.length - ext.length - 1)).toLowerCase();
  const hasExtension = FILE_EXTENSIONS.has(ext) && !CODE_RECEIVERS.has(receiver);
  const dotFolder = /^\.[a-z0-9][\w.-]*$/i.test(last);
  if (!value.includes("/")) return hasExtension || dotFolder;
  if (hasExtension || dotFolder) return true;
  if (/^(?:\/|~\/|\.\.?\/)/.test(value) || value.endsWith("/")) return true;
  return value.split("/").length >= 3;
}

function cacheKey(root: string, query: string): string {
  return `${root}\u0001${query}`;
}

function cachedMatch(key: string, now: number): WorkspaceMatch | null | undefined {
  const cached = settled.get(key);
  if (!cached) return undefined;
  if (cached.match) return cached.match;
  if (cached.failed || fileLinkMissExpired(cached.at, now)) {
    settled.delete(key);
    return undefined;
  }
  return null;
}

function lookup(root: string, query: string): Promise<WorkspaceMatch | null> {
  const key = cacheKey(root, query);
  const cached = cachedMatch(key, Date.now());
  if (cached !== undefined) return Promise.resolve(cached);
  let found = pending.get(key);
  if (!found) {
    const finish = (match: WorkspaceMatch | null, failed: boolean): Promise<WorkspaceMatch | null> | WorkspaceMatch | null => {
      const retry = staleLookups.delete(key);
      pending.delete(key);
      if (!match && retry) {
        settled.delete(key);
        return lookup(root, query);
      }
      settled.set(key, { match, at: Date.now(), failed });
      return match;
    };
    found = findWorkspacePath({ root, query }).then(
      (match) => finish(match, false),
      () => finish(null, true),
    );
    pending.set(key, found);
  }
  return found;
}

function applyMatch(code: HTMLElement, query: string, match: WorkspaceMatch): void {
  if (!code.isConnected || code.classList.contains("chat-file-link")) return;
  code.classList.add("chat-file-link");
  code.dataset.isDir = match.isDir ? "1" : "";
  code.dataset.filePath = match.relativePath;
  code.dataset.fileExternal = match.external ? "1" : "";
  code.setAttribute("role", "link");
  code.tabIndex = 0;
  const open = (event: Event) => {
    event.preventDefault();
    event.stopPropagation();
    window.dispatchEvent(
      new CustomEvent("chat-open-workspace-file", {
        detail: { path: query },
      }),
    );
  };
  code.addEventListener("click", open);
  code.addEventListener("keydown", (event) => {
    if (event.key === "Enter") open(event);
  });
}

function pumpLinks(): void {
  pumpScheduled = false;
  while (inFlight < MAX_IN_FLIGHT && queue.length > 0) {
    const job = queue.shift()!;
    if (!job.code.isConnected) continue;
    inFlight += 1;
    void lookup(job.root, job.query)
      .then((match) => {
        if (match) applyMatch(job.code, job.query, match);
      })
      .finally(() => {
        inFlight -= 1;
        if (queue.length > 0) schedulePump();
      });
  }
}

function schedulePump(): void {
  if (pumpScheduled || inFlight >= MAX_IN_FLIGHT) return;
  pumpScheduled = true;
  const run = () => pumpLinks();
  if (typeof window.requestIdleCallback === "function") {
    window.requestIdleCallback(run, { timeout: 400 });
  } else {
    window.setTimeout(run, 32);
  }
}

/** File names in a reply become links once the file is found in the project. */
export function linkFileMentions(container: HTMLElement, retryMiss = false): void {
  const project = rootOf().trim();
  const root = project && project !== "—" ? project : "/";
  const refreshed = retryMiss ? new Set<string>() : null;
  scanFileMentions(container, root, refreshed, retryMiss ? new Set(queue.filter((j) => j.root === root).map((j) => j.code)) : null);
  if (queue.length > 0) schedulePump();
}

function scanFileMentions(
  container: HTMLElement,
  root: string,
  refreshed: Set<string> | null,
  queued: Set<HTMLElement> | null,
): void {
  for (const code of container.querySelectorAll<HTMLElement>("code")) {
    if (code.closest("pre, a, .chat-file-link")) continue;
    const query = code.textContent?.trim() ?? "";
    if (!looksLikeFileMention(query)) continue;
    if (root === "/" && !/^(?:\/|~\/)/.test(query)) continue;
    const key = cacheKey(root, query);
    if (refreshed && !refreshed.has(key)) {
      refreshed.add(key);
      const previous = settled.get(key);
      if (previous && !previous.match) settled.delete(key);
      // A queued job will only start after this scan, so it already sees the new state.
      if (pending.has(key)) staleLookups.add(key);
    }
    const cached = cachedMatch(key, Date.now());
    if (cached) {
      applyMatch(code, query, cached);
      continue;
    }
    if (cached === null) continue;
    if (queued?.has(code)) continue;
    queued?.add(code);
    queue.push({ root, query, code });
  }
}

function currentTurn(messages: ChatMessage[]): ChatMessage[] {
  let start = messages.length;
  while (start > 0) {
    const message = messages[start - 1]!;
    if (message.role === "user" && !message.added) break;
    start -= 1;
  }
  return messages.slice(start);
}

/** Shell builds and unclassified tools are covered by the final retry when the turn ends. */
export function shouldRetryFileLinks(previous: ToolStep | undefined, update: ToolStep): boolean {
  if (update.status !== "done" || previous?.status === "done") return false;
  const kind = update.kind || previous?.kind || "";
  return kind === "write" || kind === "edit" || kind === "create" || kind === "subagent";
}

export function findTurnToolStep(messages: ChatMessage[], id: string): ToolStep | undefined {
  for (let i = messages.length - 1; i >= 0; i -= 1) {
    const message = messages[i]!;
    if (message.role === "user" && !message.added) break;
    if (message.role === "tool" && message.step?.id === id) return message.step;
  }
  return undefined;
}

/** Recheck only the assistant bubbles of the latest turn after files may have been created. */
export function retryTurnFileLinks(log: HTMLElement | null, messages: ChatMessage[] | undefined): void {
  if (!log || !messages) return;
  const ids = new Set<string>();
  for (const message of currentTurn(messages)) {
    if (message.role === "assistant") ids.add(message.id);
  }
  if (ids.size === 0) return;
  const project = rootOf().trim();
  const root = project && project !== "—" ? project : "/";
  const refreshed = new Set<string>();
  const queued = new Set(queue.filter((job) => job.root === root).map((job) => job.code));
  for (const bubble of log.querySelectorAll<HTMLElement>(".chat-bubble.assistant[data-message-id]")) {
    if (ids.has(bubble.dataset.messageId ?? "")) scanFileMentions(bubble, root, refreshed, queued);
  }
  if (queue.length > 0) schedulePump();
}
