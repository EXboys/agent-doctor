import { perfMark } from "./perf-probe";
import { convertFileSrc } from "@tauri-apps/api/core";
import { t } from "../i18n";
import { highlightCode, isPlainFenceLanguage, verticalWheelStaysInCodeBlock } from "./code-highlight";
import type { ChatAttachment, CopyIdleKind } from "./types";
import { IMAGE_EXTS, SHORT_MSG_COPY_CHARS, SHORT_MSG_COPY_LINES } from "./types";

export function fileNameFromPath(path: string): string {
  const parts = path.replace(/\\/g, "/").split("/");
  return parts[parts.length - 1] || path;
}

export function isImagePath(path: string): boolean {
  const ext = fileNameFromPath(path).split(".").pop()?.toLowerCase() ?? "";
  return IMAGE_EXTS.includes(ext);
}

export function bubblePlainText(bubble: HTMLElement): string {
  return (bubble.innerText ?? "").trim();
}

export function isShortCopyLayout(bubble: HTMLElement, source: string): boolean {
  if (bubble.querySelector("pre, .chat-code-block, table, .chat-bubble-attachments")) return false;
  const text = source.trim();
  if (!text) return false;
  const lines = text.split(/\n/).filter((line) => line.trim().length > 0);
  return text.length <= SHORT_MSG_COPY_CHARS && lines.length <= SHORT_MSG_COPY_LINES;
}

export function copyIconSvg(kind: "copy" | "check"): string {
  if (kind === "check") {
    return `<svg width="14" height="14" viewBox="0 0 24 24" fill="none" aria-hidden="true"><path d="M20 6L9 17l-5-5" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>`;
  }
  return `<svg width="14" height="14" viewBox="0 0 24 24" fill="none" aria-hidden="true"><rect x="9" y="9" width="13" height="13" rx="2" stroke="currentColor" stroke-width="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>`;
}

export function copyIdleLabel(kind: CopyIdleKind): string {
  return kind === "code" ? t("chat.copyCode") : t("chat.copy");
}

export function setCopyButtonState(
  btn: HTMLButtonElement,
  state: "idle" | "copied" | "failed",
  idleKind: CopyIdleKind = "text",
): void {
  const label =
    state === "copied" ? t("chat.copied") : state === "failed" ? t("chat.copyFailed") : copyIdleLabel(idleKind);
  const icon = copyIconSvg(state === "copied" ? "check" : "copy");
  btn.classList.toggle("is-copied", state === "copied");
  btn.title = label;
  btn.setAttribute("aria-label", label);
  if (btn.classList.contains("chat-code-copy")) {
    btn.innerHTML = `${icon}<span class="chat-code-copy-label">${label}</span>`;
    return;
  }
  btn.innerHTML = icon;
}

export async function copyTextToClipboard(text: string): Promise<void> {
  if (navigator.clipboard?.writeText) {
    await navigator.clipboard.writeText(text);
    return;
  }
  const area = document.createElement("textarea");
  area.value = text;
  area.setAttribute("readonly", "");
  area.style.position = "fixed";
  area.style.left = "-9999px";
  document.body.appendChild(area);
  area.select();
  document.execCommand("copy");
  area.remove();
}

export async function runCopyButton(
  btn: HTMLButtonElement,
  getText: () => string,
  idleKind: CopyIdleKind,
): Promise<void> {
  const raw = getText();
  const text = idleKind === "code" ? raw.replace(/\n+$/, "") : raw.trim();
  if (!text) return;
  try {
    await copyTextToClipboard(text);
    setCopyButtonState(btn, "copied", idleKind);
    window.setTimeout(() => {
      if (!btn.isConnected) return;
      setCopyButtonState(btn, "idle", idleKind);
    }, 1600);
  } catch {
    setCopyButtonState(btn, "failed", idleKind);
    window.setTimeout(() => {
      if (!btn.isConnected) return;
      setCopyButtonState(btn, "idle", idleKind);
    }, 1600);
  }
}

export function createCopyActionButton(
  idleKind: CopyIdleKind,
  getText: () => string,
): HTMLButtonElement {
  const btn = document.createElement("button");
  btn.type = "button";
  btn.className = "chat-msg-copy";
  btn.dataset.copyKind = idleKind;
  btn.hidden = true;
  setCopyButtonState(btn, "idle", idleKind);
  btn.addEventListener("click", () => {
    void runCopyButton(btn, getText, idleKind);
  });
  return btn;
}

export function syncMessageCopyActions(
  wrap: HTMLElement,
  bubble: HTMLElement,
  streaming: boolean,
  layoutSource: string,
  showCopy = true,
): void {
  const hasText = layoutSource.trim().length > 0;
  const show = hasText && !streaming;
  const actions = wrap.querySelector<HTMLElement>(":scope > .chat-msg-actions");
  const btn = actions?.querySelector<HTMLButtonElement>(".chat-msg-copy");
  const time = actions?.querySelector<HTMLTimeElement>("time.chat-msg-time");
  // The time belongs on the same fragment as the copy: the end of the turn.
  if (time) {
    if (!show || !showCopy) time.hidden = true;
    else if (time.dataset.at) time.hidden = false;
  }
  if (btn) {
    const kind: CopyIdleKind = btn.dataset.copyKind === "code" ? "code" : "text";
    const visible = show && showCopy;
    btn.hidden = !visible;
    if (visible) setCopyButtonState(btn, "idle", kind);
  }
  const copyVisible = Boolean(btn && !btn.hidden);
  const timeVisible = Boolean(time && !time.hidden);
  if (actions) actions.hidden = !copyVisible && !timeVisible;
  // Inline copy is a user-bubble layout; the assistant copy always sits below the text.
  const compact =
    show && isShortCopyLayout(bubble, layoutSource) && wrap.classList.contains("chat-msg-user");
  wrap.classList.toggle("is-compact", compact);
}

function fenceLanguage(pre: HTMLElement): string {
  return pre.querySelector("code")?.className.match(/language-([\w+-]+)/)?.[1]?.toLowerCase() ?? "";
}

function wheelPixels(delta: number, mode: number): number {
  if (mode === 1) return delta * 16;
  if (mode === 2) return delta * window.innerHeight;
  return delta;
}

function nearestVerticalScroller(start: HTMLElement): HTMLElement | null {
  let node = start.parentElement;
  while (node) {
    const overflowY = getComputedStyle(node).overflowY;
    if (
      (overflowY === "auto" || overflowY === "scroll") &&
      node.scrollHeight > node.clientHeight + 1
    ) {
      return node;
    }
    node = node.parentElement;
  }
  return null;
}

function bindCodeBlockWheel(pre: HTMLElement): void {
  pre.addEventListener(
    "wheel",
    (event) => {
      if (event.ctrlKey || event.metaKey || event.shiftKey) return;
      const deltaY = wheelPixels(event.deltaY, event.deltaMode);
      const deltaX = wheelPixels(event.deltaX, event.deltaMode);
      if (Math.abs(deltaY) < Math.abs(deltaX)) return;
      const maxTop = pre.scrollHeight - pre.clientHeight;
      if (verticalWheelStaysInCodeBlock(deltaY, pre.scrollTop, maxTop)) return;
      const parent = nearestVerticalScroller(pre);
      if (!parent) return;
      event.preventDefault();
      parent.scrollTop += deltaY;
    },
    { passive: false },
  );
}

let pendingCodeObserver: IntersectionObserver | null = null;

/** Tokenizing is O(text) with a big constant; past this size the block
 * renders plain (Telegram cuts over-long parts at 900dp for the same
 * reason) and the next scroll no longer freezes on one block. */
const HIGHLIGHT_MAX_CHARS = 20_000;

function highlightWrappedCode(wrap: HTMLElement): void {
  if (wrap.dataset.highlighted === "1") return;
  const code = wrap.querySelector("pre code");
  const language = wrap.dataset.language ?? "";
  const text = code?.textContent ?? "";
  if (code && language && !isPlainFenceLanguage(language) && text.length <= HIGHLIGHT_MAX_CHARS) {
    perfMark("code-highlight");
    code.innerHTML = highlightCode(text, language);
  }
  wrap.dataset.highlighted = "1";
  delete wrap.dataset.highlightPending;
}

function codeHighlightObserver(): IntersectionObserver | null {
  if (typeof IntersectionObserver !== "function") return null;
  if (!pendingCodeObserver) {
    pendingCodeObserver = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          const wrap = entry.target;
          if (!(wrap instanceof HTMLElement)) continue;
          if (!wrap.isConnected || !entry.isIntersecting) {
            if (!wrap.isConnected) pendingCodeObserver?.unobserve(wrap);
            continue;
          }
          pendingCodeObserver?.unobserve(wrap);
          highlightWrappedCode(wrap);
        }
      },
      { root: null, rootMargin: "800px 0px" },
    );
  }
  return pendingCodeObserver;
}

/** Drop highlight watches inside a log that is about to be rebuilt. */
export function releaseDeferredHighlights(root: HTMLElement): void {
  if (!pendingCodeObserver) return;
  for (const wrap of root.querySelectorAll<HTMLElement>("[data-highlight-pending]")) {
    pendingCodeObserver.unobserve(wrap);
  }
}

export function enhanceCodeBlocks(root: HTMLElement, opts?: { defer?: boolean }): void {
  const defer = opts?.defer === true;
  for (const pre of Array.from(root.querySelectorAll("pre"))) {
    if (pre.parentElement?.classList.contains("chat-code-block")) continue;
    const code = pre.querySelector("code");
    const language = fenceLanguage(pre);
    const plain = isPlainFenceLanguage(language);
    const wrap = document.createElement("div");
    wrap.className = plain ? "chat-code-block is-plain" : "chat-code-block is-source";
    if (!plain) wrap.dataset.language = language;
    pre.replaceWith(wrap);

    const bar = document.createElement("div");
    bar.className = "chat-code-bar";
    const lang = document.createElement("span");
    lang.className = "chat-code-lang";
    lang.textContent = plain ? t("chat.codePlain") : language;
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "chat-code-copy";
    setCopyButtonState(btn, "idle", "code");
    btn.addEventListener("click", (event) => {
      event.stopPropagation();
      const source = pre.querySelector("code");
      const text = source?.textContent ?? pre.textContent ?? "";
      void runCopyButton(btn, () => text, "code");
    });
    bar.append(lang, btn);
    wrap.append(bar, pre);
    bindCodeBlockWheel(pre);
    if (plain || !code) continue;
    const observer = defer ? codeHighlightObserver() : null;
    if (observer) {
      wrap.dataset.highlightPending = "1";
      observer.observe(wrap);
    } else {
      highlightWrappedCode(wrap);
    }
  }
}

export function renderAttachmentStrip(attachments: ChatAttachment[] | undefined): HTMLElement | null {
  if (!attachments?.length) return null;
  const strip = document.createElement("div");
  strip.className = "chat-bubble-attachments";
  for (const item of attachments) {
    if (item.kind === "image") {
      const img = document.createElement("img");
      img.className = "chat-bubble-attachment-image";
      img.src = convertFileSrc(item.path);
      img.alt = item.name;
      img.title = t("chat.imageZoom");
      img.width = 240;
      img.height = 160;
      strip.appendChild(img);
    } else {
      const chip = document.createElement("span");
      chip.className = "chat-bubble-attachment-file";
      chip.textContent = item.name;
      chip.title = item.path;
      strip.appendChild(chip);
    }
  }
  return strip;
}

export function msgWrap(el: HTMLElement, role: "assistant" | "user"): HTMLElement {
  return el.closest(`.chat-msg-${role}`) ?? el;
}

export function assistantMsgWrap(bubble: HTMLElement): HTMLElement {
  return msgWrap(bubble, "assistant");
}

/** Today keeps the clock time; anything older counts the days since. */
export function formatTime(ts: number): string {
  try {
    const date = new Date(ts);
    const now = new Date();
    const sameDay =
      date.getFullYear() === now.getFullYear() &&
      date.getMonth() === now.getMonth() &&
      date.getDate() === now.getDate();
    if (sameDay) {
      return new Intl.DateTimeFormat(undefined, {
        hour: "2-digit",
        minute: "2-digit",
      }).format(date);
    }
    const startOfDay = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
    const days = Math.max(1, Math.round((startOfDay(now) - startOfDay(date)) / 86_400_000));
    return t("chat.sessionDaysAgo", { count: String(days) });
  } catch {
    return "";
  }
}
