import { t } from "../i18n";

/** Mouse-move takeover only applies while the assistant is driving the real pointer. */
export function computerTakeoverApplies(mode: string): boolean {
  return mode === "drive";
}

export function paintComputerTakeoverRow(
  mode: string,
  mouseTakeover: boolean,
  root: ParentNode = document,
): void {
  const applies = computerTakeoverApplies(mode);
  const title = root.querySelector<HTMLElement>("#chat-settings-computer-takeover-title");
  const hint = root.querySelector<HTMLElement>("#chat-settings-computer-takeover-hint");
  const toggle = root.querySelector<HTMLInputElement>("#chat-settings-computer-takeover");

  if (title) {
    title.hidden = !applies;
    if (applies) title.textContent = t("chat.computerTakeoverTitle");
  }
  if (hint) {
    hint.textContent = applies
      ? t("chat.computerTakeoverHint")
      : t("chat.computerTakeoverIdleHint");
    hint.dataset.i18n = applies ? "chat.computerTakeoverHint" : "chat.computerTakeoverIdleHint";
  }
  if (toggle) {
    toggle.hidden = !applies;
    toggle.disabled = !applies;
    toggle.checked = mouseTakeover;
    toggle.setAttribute("aria-label", t("chat.computerTakeoverSwitch"));
  }
}
