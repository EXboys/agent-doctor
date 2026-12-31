import { t } from "../i18n";
import { closePhraseMenu, phraseMenuOpen } from "./phrases";

const btn = () => document.querySelector<HTMLButtonElement>("#chat-add");
const menu = () => document.querySelector<HTMLElement>("#chat-add-menu");

function syncProxyItems(m: HTMLElement): void {
  for (const item of m.querySelectorAll<HTMLButtonElement>("[data-proxy]")) {
    const sel = item.dataset.proxy;
    const src = sel ? document.querySelector<HTMLButtonElement>(sel) : null;
    item.hidden = !src || src.hidden;
    item.disabled = !src || src.disabled;
  }
}

function setOpen(open: boolean): void {
  const b = btn();
  const m = menu();
  if (!b || !m) return;
  if (open) {
    closePhraseMenu();
    syncProxyItems(m);
    const rect = b.getBoundingClientRect();
    const box = document.querySelector(".chat-composer-box")?.getBoundingClientRect();
    const width = Math.min(300, window.innerWidth - 16);
    const left = Math.max(8, Math.min(rect.left, window.innerWidth - width - 8));
    const anchorTop = box?.top ?? rect.top;
    m.style.left = `${left}px`;
    m.style.bottom = `${window.innerHeight - anchorTop + 8}px`;
    m.style.width = `${width}px`;
    m.style.maxHeight = `${Math.min(560, Math.max(180, anchorTop - 20))}px`;
  } else {
    closePhraseMenu();
    m.style.left = "";
    m.style.bottom = "";
    m.style.width = "";
    m.style.maxHeight = "";
  }
  m.hidden = !open;
  b.setAttribute("aria-expanded", open ? "true" : "false");
  b.classList.toggle("is-open", open);
}

export function closeMoreMenu(): void {
  setOpen(false);
}

export function syncMoreLabels(): void {
  const b = btn();
  if (!b) return;
  b.title = t("chat.add");
  b.setAttribute("aria-label", t("chat.add"));
}

export function bindMoreMenu(): void {
  const b = btn();
  const m = menu();
  if (!b || !m) return;
  syncMoreLabels();
  b.addEventListener("click", (event) => {
    event.stopPropagation();
    setOpen(m.hidden);
  });
  m.addEventListener(
    "click",
    (event) => {
      const target = event.target as HTMLElement | null;
      if (!target) return;
      const proxy = target.closest<HTMLButtonElement>("[data-proxy]");
      if (proxy?.dataset.proxy) {
        event.preventDefault();
        event.stopPropagation();
        setOpen(false);
        document.querySelector<HTMLButtonElement>(proxy.dataset.proxy)?.click();
        return;
      }
      if (target.closest("#chat-attach, .chat-phrase-item")) {
        queueMicrotask(() => setOpen(false));
      }
    },
    true,
  );
  document.addEventListener("pointerdown", (event) => {
    if (m.hidden) return;
    const target = event.target as Node;
    if (m.contains(target) || b.contains(target)) return;
    setOpen(false);
  });
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && !m.hidden && !phraseMenuOpen()) {
      setOpen(false);
      b.focus();
    }
  });
}
