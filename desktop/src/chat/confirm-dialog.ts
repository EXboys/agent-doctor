import { t } from "../i18n";

type ConfirmOpts = {
  title: string;
  body: string;
  confirmLabel: string;
  cancelLabel: string;
};

let pending: ((ok: boolean) => void) | null = null;

function layer(): HTMLElement {
  let el = document.querySelector<HTMLElement>("#chat-confirm");
  if (el) return el;
  el = document.createElement("div");
  el.id = "chat-confirm";
  el.className = "chat-confirm";
  el.hidden = true;
  el.innerHTML = `
    <div class="chat-confirm-card" role="dialog" aria-modal="true" aria-labelledby="chat-confirm-title">
      <h2 id="chat-confirm-title" class="chat-confirm-title"></h2>
      <p id="chat-confirm-body" class="chat-confirm-body"></p>
      <div class="chat-confirm-actions">
        <button type="button" class="chat-confirm-cancel"></button>
        <button type="button" class="chat-confirm-ok"></button>
      </div>
    </div>`;
  document.body.append(el);
  el.addEventListener("click", (event) => {
    if (event.target === el) finish(false);
  });
  el.querySelector(".chat-confirm-cancel")?.addEventListener("click", () => finish(false));
  el.querySelector(".chat-confirm-ok")?.addEventListener("click", () => finish(true));
  el.addEventListener("keydown", (event) => {
    if (event.key === "Escape") {
      event.preventDefault();
      finish(false);
    }
  });
  return el;
}

function finish(ok: boolean): void {
  const done = pending;
  pending = null;
  const el = document.querySelector<HTMLElement>("#chat-confirm");
  if (el) el.hidden = true;
  done?.(ok);
}

export function askConfirm(opts: ConfirmOpts): Promise<boolean> {
  const el = layer();
  const title = el.querySelector("#chat-confirm-title");
  const body = el.querySelector("#chat-confirm-body");
  const cancel = el.querySelector<HTMLButtonElement>(".chat-confirm-cancel");
  const ok = el.querySelector<HTMLButtonElement>(".chat-confirm-ok");
  if (!ok || !cancel) {
    return Promise.resolve(window.confirm(`${opts.title}\n\n${opts.body}`));
  }
  if (title) title.textContent = opts.title;
  if (body) body.textContent = opts.body;
  cancel.textContent = opts.cancelLabel;
  ok.textContent = opts.confirmLabel;
  el.hidden = false;
  ok.focus();
  return new Promise((resolve) => {
    pending = resolve;
  });
}

export function askDeleteChat(name: string): Promise<boolean> {
  return askConfirm({
    title: t("chat.deleteSession"),
    body: t("chat.deleteSessionConfirmNamed", { name }),
    confirmLabel: t("chat.deleteSessionConfirmAction"),
    cancelLabel: t("chat.deleteSessionCancel"),
  });
}
