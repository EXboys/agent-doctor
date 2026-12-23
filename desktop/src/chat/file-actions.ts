import { t } from "../i18n";
import { copyChatFile, openChatFile, revealChatFile } from "../ipc";

let menu: HTMLElement | null = null;

function hideMenu(): void {
  menu?.remove();
  menu = null;
}

function absolutePath(root: string, match: { relativePath: string; external: boolean }): string {
  if (match.external || match.relativePath.startsWith("/") || /^[a-zA-Z]:[\\/]/.test(match.relativePath)) {
    return match.relativePath;
  }
  const base = root.replace(/\/+$/, "");
  return `${base}/${match.relativePath.replace(/^\.\//, "")}`;
}

export function showChatFileActions(
  anchor: HTMLElement,
  root: string,
  match: { relativePath: string; isDir: boolean; external: boolean },
  setStatus: (text: string, tone?: "ok" | "warn" | "error" | "muted") => void,
): void {
  hideMenu();
  const path = absolutePath(root, match);
  const box = document.createElement("div");
  box.className = "chat-file-actions";
  box.setAttribute("role", "menu");
  const add = (label: string, run: () => Promise<void>) => {
    const button = document.createElement("button");
    button.type = "button";
    button.setAttribute("role", "menuitem");
    button.textContent = label;
    button.addEventListener("click", (event) => {
      event.preventDefault();
      event.stopPropagation();
      hideMenu();
      void run().catch(() => setStatus(t("chat.fileActionFailed"), "warn"));
    });
    box.appendChild(button);
  };
  add(t("chat.fileReveal"), async () => {
    await revealChatFile({ path });
    setStatus(t("chat.fileRevealed"), "ok");
  });
  if (!match.isDir) {
    add(t("chat.fileOpenDefault"), async () => {
      await openChatFile({ path });
      setStatus(t("chat.fileOpened"), "ok");
    });
    add(t("chat.fileCopy"), async () => {
      await copyChatFile({ path });
      setStatus(t("chat.fileCopied"), "ok");
    });
  }
  document.body.appendChild(box);
  const rect = anchor.getBoundingClientRect();
  box.style.left = `${Math.max(8, rect.left)}px`;
  box.style.top = `${rect.bottom + 4}px`;
  menu = box;
  const first = box.querySelector("button");
  first?.focus();
}

export function installChatFileActions(
  setStatus: (text: string, tone?: "ok" | "warn" | "error" | "muted") => void,
  rootOf: () => string,
): void {
  document.addEventListener("click", (event) => {
    if (menu && event.target instanceof Node && !menu.contains(event.target)) hideMenu();
  });
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape") hideMenu();
  });
  document.addEventListener("contextmenu", (event) => {
    const target = event.target;
    if (!(target instanceof Element)) return;
    const link = target.closest<HTMLElement>(".chat-file-link");
    if (!link) return;
    event.preventDefault();
    const path = link.dataset.filePath?.trim();
    if (!path) return;
    showChatFileActions(
      link,
      rootOf(),
      {
        relativePath: path,
        isDir: link.dataset.isDir === "1",
        external: link.dataset.fileExternal === "1",
      },
      setStatus,
    );
  });
  document.addEventListener("keydown", (event) => {
    if (event.key !== "ContextMenu" && !(event.shiftKey && event.key === "F10")) return;
    const active = document.activeElement;
    if (!(active instanceof HTMLElement) || !active.classList.contains("chat-file-link")) return;
    const path = active.dataset.filePath?.trim();
    if (!path) return;
    event.preventDefault();
    showChatFileActions(
      active,
      rootOf(),
      {
        relativePath: path,
        isDir: active.dataset.isDir === "1",
        external: active.dataset.fileExternal === "1",
      },
      setStatus,
    );
  });
}
