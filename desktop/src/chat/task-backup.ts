/** Copy the project before a task edits it, and offer the way back afterwards. */

import { t } from "../i18n";
import {
  taskBackupCreate,
  taskBackupFinish,
  taskBackupInfo,
  taskBackupRestore,
  type TaskBackupInfo,
} from "../ipc";

/** The task never started, because its files could not be copied first. */
export class NoBackupError extends Error {
  constructor(code: string) {
    super(backupFailureText(code));
    this.name = "NoBackupError";
  }
}

function backupFailureText(code: string): string {
  switch (code) {
    case "no_folder":
      return t("chat.backupNoFolder");
    case "too_broad":
    case "too_large":
      return t("chat.backupTooLarge");
    default:
      return t("chat.backupFailed");
  }
}

/** undefined = not asked yet, null = nothing to put back. */
const known = new Map<string, TaskBackupInfo | null>();
const loading = new Set<string>();
const failures = new Map<string, string>();
let onChange: () => void = () => {};

export function setTaskBackupListener(listener: () => void): void {
  onChange = listener;
}

/** False means: do not start. The reason waits in `takeBackupFailure`. */
export async function backUpBeforeTask(sessionId: string, projectPath: string | null): Promise<boolean> {
  failures.delete(sessionId);
  try {
    if (!projectPath?.trim()) throw "no_folder";
    await taskBackupCreate(projectPath.trim(), sessionId);
    known.delete(sessionId);
    return true;
  } catch (error) {
    failures.set(sessionId, typeof error === "string" ? error : "failed");
    return false;
  }
}

export function takeBackupFailure(sessionId: string): NoBackupError {
  const code = failures.get(sessionId) ?? "failed";
  failures.delete(sessionId);
  return new NoBackupError(code);
}

/** Without this note a restore still works, it only asks more carefully. */
export async function noteTaskFinished(sessionId: string): Promise<void> {
  await taskBackupFinish(sessionId).catch(() => {});
  known.delete(sessionId);
  onChange();
}

export function taskBackupFor(sessionId: string): TaskBackupInfo | null {
  const info = known.get(sessionId);
  if (info !== undefined) return info;
  if (!loading.has(sessionId)) {
    loading.add(sessionId);
    void taskBackupInfo(sessionId)
      .catch(() => null)
      .then((next) => {
        loading.delete(sessionId);
        known.set(sessionId, next ?? null);
        if (next) onChange();
      });
  }
  return null;
}

/** Ask again right before a restore: files may have moved on while the panel was open. */
export async function freshTaskBackup(sessionId: string): Promise<TaskBackupInfo | null> {
  const info = await taskBackupInfo(sessionId).catch(() => null);
  known.set(sessionId, info ?? null);
  return info ?? null;
}

export async function restoreTask(sessionId: string, acceptChanges: boolean): Promise<void> {
  try {
    await taskBackupRestore(sessionId, acceptChanges);
  } finally {
    known.delete(sessionId);
  }
}
