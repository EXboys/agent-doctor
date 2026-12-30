/** "3 files changed · Undo" in the task details. */

import { t } from "../../i18n";
import type { TaskBackupInfo } from "../../ipc";
import { askConfirm } from "../confirm-dialog";
import { freshTaskBackup, restoreTask, taskBackupFor } from "../task-backup";

const failed = new Set<string>();
const busy = new Set<string>();
/** The panel is redrawn often; an opened list stays open. */
const opened = new Set<string>();

function confirmBody(info: TaskBackupInfo): string {
  const parts = [t("chat.backupConfirmBody", { count: String(info.files.length) })];
  if (info.changedSince.length > 0) {
    const names = info.changedSince.slice(0, 3).join("、");
    parts.push(t("chat.backupConfirmChanged", { count: String(info.changedSince.length), names }));
  }
  if (info.uncertain) parts.push(t("chat.backupConfirmUncertain"));
  parts.push(t("chat.backupConfirmLimit"));
  return parts.join(" ");
}

async function undo(sessionId: string, repaint: () => void): Promise<void> {
  failed.delete(sessionId);
  const info = await freshTaskBackup(sessionId);
  if (!info || info.restored) {
    if (!info) failed.add(sessionId);
    repaint();
    return;
  }
  const ok = await askConfirm({
    title: t("chat.backupConfirmTitle"),
    body: confirmBody(info),
    confirmLabel: t("chat.backupUndo"),
    cancelLabel: t("chat.deleteSessionCancel"),
  });
  if (!ok) return;
  busy.add(sessionId);
  repaint();
  // Only what the dialog warned about is accepted; a newer edit stops the restore.
  await restoreTask(sessionId, info.uncertain || info.changedSince.length > 0).catch(() => {
    failed.add(sessionId);
  });
  busy.delete(sessionId);
  repaint();
}

/** Null when this task changed no files, or its copy has expired. */
export function buildBackupBlock(sessionId: string, running: boolean, repaint: () => void): HTMLElement | null {
  if (running) return null;
  const info = taskBackupFor(sessionId);
  if (!info || info.files.length === 0) {
    if (!failed.has(sessionId)) return null;
    const note = document.createElement("p");
    note.className = "chat-task-backup-note is-error";
    note.textContent = t("chat.backupUndoFailed");
    return note;
  }

  const box = document.createElement("details");
  box.className = "chat-task-backup";
  const head = document.createElement("summary");
  const label = document.createElement("span");
  label.textContent = info.restored
    ? t("chat.backupRestored")
    : t("chat.backupChanged", { count: String(info.files.length) });
  head.append(label);
  if (!info.restored) {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "chat-line-btn";
    btn.disabled = busy.has(sessionId);
    btn.textContent = btn.disabled ? t("chat.backupUndoing") : t("chat.backupUndo");
    btn.title = t("chat.backupKept");
    btn.addEventListener("click", (event) => {
      event.preventDefault();
      event.stopPropagation();
      void undo(sessionId, repaint);
    });
    head.append(btn);
  }
  box.append(head);

  const list = document.createElement("ul");
  for (const file of info.files.slice(0, 50)) {
    const row = document.createElement("li");
    const kind = document.createElement("span");
    kind.className = `chat-task-backup-kind is-${file.kind}`;
    kind.textContent = t(
      file.kind === "added" ? "chat.backupAdded" : file.kind === "deleted" ? "chat.backupDeleted" : "chat.backupEdited",
    );
    const name = document.createElement("span");
    name.className = "chat-task-backup-name";
    name.textContent = file.path;
    name.title = file.path;
    row.append(kind, name);
    list.append(row);
  }
  if (info.files.length > 50) {
    const more = document.createElement("li");
    more.textContent = t("chat.backupMore", { count: String(info.files.length - 50) });
    list.append(more);
  }
  box.append(list);
  box.open = opened.has(sessionId);
  box.addEventListener("toggle", () => {
    if (box.open) opened.add(sessionId);
    else opened.delete(sessionId);
  });
  if (failed.has(sessionId)) {
    const note = document.createElement("p");
    note.className = "chat-task-backup-note is-error";
    note.textContent = t("chat.backupUndoFailed");
    box.append(note);
    box.open = true;
  }
  return box;
}
