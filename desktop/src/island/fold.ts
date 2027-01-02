import { getLocale } from "../i18n";
import { islandSetHover } from "../ipc";
import { actionsEl, islandState, root } from "./state";

export function isStatusChip(): boolean {
  return document.documentElement.classList.contains("is-status-chip");
}

/** Fold the card now, whatever is typed in it. */
export function foldCard(): void {
  window.clearTimeout(islandState.hoverTimer);
  if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
  islandState.pointerInside = false;
  void islandSetHover(false, false).catch(() => {});
}

export function bindFoldButton(): void {
  const button = document.querySelector<HTMLButtonElement>("#island-fold");
  if (!button || !isStatusChip()) return;
  button.addEventListener("click", (event) => {
    event.stopPropagation();
    foldCard();
  });
  // The width changes with the language, which also refreshes the hint.
  new ResizeObserver(() => {
    if (button.offsetWidth) root?.style.setProperty("--island-fold-width", `${button.offsetWidth}px`);
    button.title =
      getLocale() === "en"
        ? "Collapse this card. Clicking outside or pressing Esc works too"
        : "收起这张卡片，点卡片外面或按 Esc 也可以";
  }).observe(button);
  // Voice input holds the card open until it ends, so folding would do nothing.
  void import("@tauri-apps/api/event")
    .then(({ listen }) =>
      listen<{ phase?: string }>("voice-ptt-state", (event) => {
        const phase = event.payload?.phase ?? "idle";
        root?.classList.toggle("is-voice-peek", phase !== "idle");
      }),
    )
    .catch(() => {});
}

const drafts = new Map<string, string>();

function replyField(): HTMLTextAreaElement | null {
  return actionsEl?.querySelector<HTMLTextAreaElement>("textarea.island-reply") ?? null;
}

/** Keep a half-typed reply across a fold. Secret fields are never kept. */
export function keepReplyDraft(): void {
  const field = replyField();
  const key = islandState.renderedRequest;
  if (!field || !key) return;
  if (field.value.trim() && !field.disabled) drafts.set(key, field.value);
  else drafts.delete(key);
}

export function restoreReplyDraft(): void {
  const field = replyField();
  const draft = drafts.get(islandState.renderedRequest);
  if (!field || !draft || field.value) return;
  field.value = draft;
  field.dispatchEvent(new Event("input"));
}
