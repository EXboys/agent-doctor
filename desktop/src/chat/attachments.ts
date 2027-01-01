import { convertFileSrc } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open } from "@tauri-apps/plugin-dialog";
import { withErrorDetail } from "../friendly-error";
import { t } from "../i18n";
import {
  clipboardFilePaths,
  existingLocalPaths,
  savePastedImage,
  savePastedText,
} from "../ipc";
import {
  pathsFromFileList,
  planClipboardPaste,
  textMatchesFileNames,
} from "./clipboard-paste";
import { isLongPaste } from "./long-paste";
import { fileNameFromPath, isImagePath } from "./copy-ui";
import { isPastedTextPath } from "./long-paste";
import { uid } from "./store";
import { MAX_ATTACHMENTS, type ChatAttachment } from "./types";

export type AttachmentsDeps = {
  attachmentsEl: HTMLElement;
  composerBoxEl: HTMLElement;
  isComposerLocked: () => boolean;
  getPendingAttachments: () => ChatAttachment[];
  setPendingAttachments: (items: ChatAttachment[]) => void;
  getActiveSessionId?: () => string;
  promptEl?: () => HTMLTextAreaElement | null;
  setStatus: (text: string, tone?: "ok" | "warn" | "error" | "muted") => void;
  /** Fired after any pending-attachment render, so side UI (screenshot chips) can follow. */
  onChanged?: () => void;
  /** A file chosen for a chat the user already left is stored on that chat's draft. */
  onDeferredAttachments?: (sessionId: string, items: ChatAttachment[]) => void;
  onLongPasteUndo?: (text: string) => void;
};

export type AttachmentsApi = ReturnType<typeof createAttachmentsController>;

export function createAttachmentsController(deps: AttachmentsDeps) {
  function renderPendingAttachments(): void {
    const pending = deps.getPendingAttachments();
    deps.attachmentsEl.replaceChildren();
    deps.attachmentsEl.hidden = pending.length === 0;
    for (const item of pending) {
      const chip = document.createElement("div");
      chip.className = "chat-attach-chip";

      if (item.kind === "image") {
        const img = document.createElement("img");
        img.className = "chat-attach-thumb";
        img.alt = item.name;
        try {
          img.src = convertFileSrc(item.path);
          chip.appendChild(img);
        } catch {
          const icon = document.createElement("div");
          icon.className = "chat-attach-icon";
          icon.textContent = "IMG";
          chip.appendChild(icon);
        }
      } else {
        const icon = document.createElement("div");
        icon.className = "chat-attach-icon";
        icon.textContent = "FILE";
        chip.appendChild(icon);
      }

      const name = document.createElement("span");
      name.className = "chat-attach-name";
      name.textContent = item.name;
      name.title = item.path;

      const remove = document.createElement("button");
      remove.type = "button";
      remove.className = "chat-attach-remove";
      remove.setAttribute("aria-label", t("chat.attachRemove"));
      remove.textContent = "×";
      remove.addEventListener("click", () => {
        deps.setPendingAttachments(
          deps.getPendingAttachments().filter((a) => a.id !== item.id),
        );
        renderPendingAttachments();
      });

      if (isPastedTextPath(item.path) && lastLongPaste?.path === item.path) {
        const undo = document.createElement("button");
        undo.type = "button";
        undo.className = "chat-attach-undo";
        undo.textContent = t("chat.longPasteUndo");
        undo.addEventListener("click", () => {
          const restored = lastLongPaste?.text ?? "";
          undoLongPaste();
          deps.onLongPasteUndo?.(restored);
        });
        chip.append(name, undo, remove);
      } else {
        chip.append(name, remove);
      }
      deps.attachmentsEl.appendChild(chip);
    }
    deps.onChanged?.();
  }

  function hasImageAttachment(): boolean {
    return deps.getPendingAttachments().some((item) => item.kind === "image");
  }

  function addAttachmentPaths(paths: string[], allowWhileLocked = false, sessionId?: string): void {
    const activeId = deps.getActiveSessionId?.() ?? "";
    if (sessionId && activeId && sessionId !== activeId) {
      const items: ChatAttachment[] = [];
      for (const path of paths) {
        const trimmed = path.trim();
        if (!trimmed) continue;
        if (items.some((item) => item.path === trimmed)) continue;
        items.push({
          id: uid(),
          path: trimmed,
          name: fileNameFromPath(trimmed),
          kind: isImagePath(trimmed) ? "image" : "file",
        });
      }
      if (items.length) deps.onDeferredAttachments?.(sessionId, items);
      return;
    }
    if ((!allowWhileLocked && deps.isComposerLocked()) || paths.length === 0) return;
    let pending = [...deps.getPendingAttachments()];
    let added = 0;
    for (const path of paths) {
      const trimmed = path.trim();
      if (!trimmed) continue;
      if (pending.some((a) => a.path === trimmed)) continue;
      if (pending.length >= MAX_ATTACHMENTS) {
        deps.setStatus(t("chat.attachLimit", { n: String(MAX_ATTACHMENTS) }), "warn");
        break;
      }
      const name = fileNameFromPath(trimmed);
      pending.push({
        id: uid(),
        path: trimmed,
        name,
        kind: isImagePath(trimmed) ? "image" : "file",
      });
      added += 1;
    }
    if (added > 0) {
      deps.setPendingAttachments(pending);
      renderPendingAttachments();
    }
  }

  let lastLongPaste: { path: string; text: string } | null = null;

  async function pasteLongText(event: ClipboardEvent): Promise<boolean> {
    const text = event.clipboardData?.getData("text/plain") ?? "";
    if (!isLongPaste(text)) return false;
    event.preventDefault();
    const sessionId = deps.getActiveSessionId?.() ?? "";
    try {
      const path = await savePastedText(text);
      lastLongPaste = { path, text };
      addAttachmentPaths([path], false, sessionId || undefined);
      deps.setStatus(t("chat.longPasteSaved"), "ok");
      return true;
    } catch (error) {
      deps.setStatus(withErrorDetail(t("chat.attachFailed"), error), "error");
      return true;
    }
  }

  function undoLongPaste(): boolean {
    if (!lastLongPaste) return false;
    const pending = deps.getPendingAttachments().filter((item) => item.path !== lastLongPaste?.path);
    deps.setPendingAttachments(pending);
    renderPendingAttachments();
    return true;
  }

  function takeLongPasteText(): string {
    const text = lastLongPaste?.text ?? "";
    return text;
  }

  function insertPromptText(text: string): void {
    const prompt = deps.promptEl?.();
    if (!prompt || !text) return;
    const start = prompt.selectionStart ?? prompt.value.length;
    const end = prompt.selectionEnd ?? prompt.value.length;
    prompt.setRangeText(text, start, end, "end");
    prompt.dispatchEvent(new Event("input", { bubbles: true }));
  }

  function clipboardImageFiles(event: ClipboardEvent): File[] {
    const items = [...(event.clipboardData?.items ?? [])];
    const files: File[] = [];
    for (const item of items) {
      if (!item.type.startsWith("image/")) continue;
      const file = item.getAsFile();
      if (file) files.push(file);
    }
    return files;
  }

  async function saveClipboardImages(files: File[]): Promise<void> {
    const sessionId = deps.getActiveSessionId?.() ?? "";
    const paths: string[] = [];
    for (const file of files) {
      try {
        const bytes = Array.from(new Uint8Array(await file.arrayBuffer()));
        paths.push(await savePastedImage(bytes, file.type || "image/png"));
      } catch (error) {
        deps.setStatus(withErrorDetail(t("chat.attachFailed"), error), "error");
        return;
      }
    }
    addAttachmentPaths(paths, false, sessionId || undefined);
  }

  async function pasteClipboardImages(event: ClipboardEvent): Promise<void> {
    const data = event.clipboardData;
    const text = data?.getData("text/plain") ?? "";
    const types = [...(data?.types ?? [])];
    // Read picture bytes before any await. After the paste event returns, the
    // clipboard items are no longer readable.
    const imageFiles = clipboardImageFiles(event);
    const plan = planClipboardPaste({
      text,
      uriList: data?.getData("text/uri-list") ?? "",
      filePaths: pathsFromFileList(data?.files),
      hasFilesType: types.includes("Files") || (data?.files?.length ?? 0) > 0,
      hasImage: imageFiles.length > 0,
    });
    if (plan.kind === "text") {
      // WKWebView / WebView2 may omit the "Files" type when pasting a file copied
      // from Finder or Explorer, leaving only the bare filename in text/plain.
      const sessionId = deps.getActiveSessionId?.() ?? "";
      const prompt = deps.promptEl?.();
      const beforeStart = prompt?.selectionStart ?? 0;
      void clipboardFilePaths()
        .then((native) => {
          if (!native.length) return;
          addAttachmentPaths(native, false, sessionId || undefined);
          if (prompt && text && textMatchesFileNames(text, native)) {
            const val = prompt.value;
            if (val.slice(beforeStart, beforeStart + text.length) === text) {
              prompt.setRangeText("", beforeStart, beforeStart + text.length, "start");
              prompt.dispatchEvent(new Event("input", { bubbles: true }));
            }
          }
        })
        .catch(() => {});
      return;
    }
    event.preventDefault();
    if (plan.kind === "long-text") {
      await pasteLongText(event);
      return;
    }
    if (plan.kind === "images") {
      await saveClipboardImages(imageFiles);
      return;
    }
    const sessionId = deps.getActiveSessionId?.() ?? "";
    let paths = plan.paths;
    try {
      const native = await clipboardFilePaths();
      if (native.length) paths = native;
    } catch {
      /* The running window may still be on the previous build. */
    }
    if (paths.length) {
      try {
        const existing = await existingLocalPaths(paths);
        if (existing.length) paths = existing;
      } catch {
        /* keep the paths the paste event already named */
      }
    }
    if (paths.length) {
      addAttachmentPaths(paths, false, sessionId || undefined);
      return;
    }
    // WebKit sometimes marks a picture paste as Files, with no path and no words.
    if (imageFiles.length) {
      await saveClipboardImages(imageFiles);
      return;
    }
    insertPromptText(text);
  }

  async function pickAttachments(): Promise<void> {
    if (deps.isComposerLocked()) return;
    const sessionId = deps.getActiveSessionId?.() ?? "";
    try {
      const selected = await open({
        multiple: true,
        title: t("chat.attachPick"),
      });
      if (!selected) return;
      const paths = (Array.isArray(selected) ? selected : [selected]).filter(Boolean);
      addAttachmentPaths(paths, false, sessionId || undefined);
    } catch (error) {
      const detail = String(error ?? "");
      if (/not allowed|forbidden|acl|capability/i.test(detail)) {
        deps.setStatus(t("chat.attachNeedRestart"), "warn");
        return;
      }
      deps.setStatus(withErrorDetail(t("chat.attachFailed"), error), "error");
    }
  }

  function setComposerDropTarget(active: boolean): void {
    deps.composerBoxEl.classList.toggle(
      "is-drop-target",
      active && !deps.isComposerLocked(),
    );
  }

  async function setupFileDrop(): Promise<void> {
    try {
      await getCurrentWebview().onDragDropEvent((event) => {
        const type = event.payload.type;
        if (type === "enter" || type === "over") {
          setComposerDropTarget(true);
          return;
        }
        if (type === "leave") {
          setComposerDropTarget(false);
          return;
        }
        if (type === "drop") {
          setComposerDropTarget(false);
          addAttachmentPaths(event.payload.paths ?? []);
        }
      });
    } catch {
      /* browser preview without Tauri drag-drop */
    }
  }

  return {
    renderPendingAttachments,
    addAttachmentPaths,
    pasteClipboardImages,
    undoLongPaste,
    takeLongPasteText,
    hasImageAttachment,
    pickAttachments,
    setComposerDropTarget,
    setupFileDrop,
  };
}
