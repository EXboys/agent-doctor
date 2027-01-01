import type { WorkspaceDoc } from "../ask-resources";
import { getLocale } from "../i18n";
import type { ChatSession } from "./types";
import { orderedProjectNames } from "./project-order";
import { isTaskSession } from "./task-link";

export const TASK_WORKSPACE_NAME = "task";

/** Registered workspace name for this chat (falls back to global default). */
export function sessionWorkspaceName(
  session: ChatSession,
  doc: WorkspaceDoc | null,
): string | null {
  const pinned = session.workspaceName?.trim();
  if (pinned) return pinned;
  const active = doc?.active?.trim();
  if (active && doc?.workspaces[active]) return active;
  if (!doc) return null;
  const names = Object.keys(doc.workspaces).sort();
  return names[0] ?? null;
}

export function sessionWorkspacePath(
  session: ChatSession,
  doc: WorkspaceDoc | null,
): string | null {
  const name = sessionWorkspaceName(session, doc);
  if (!name) return null;
  const path = doc?.workspaces[name]?.path?.trim();
  return path || null;
}

function folderNameFromPath(path: string | undefined): string {
  const trimmed = path?.trim().replace(/[\\/]+$/, "") ?? "";
  if (!trimmed) return "";
  const parts = trimmed.split(/[\\/]/);
  return parts[parts.length - 1]?.trim() ?? "";
}

/** Name on the project folder. A custom title wins; otherwise the folder name. */
export function projectDisplayLabel(name: string, doc: WorkspaceDoc | null): string {
  const entry = doc?.workspaces[name];
  const title = entry?.title?.trim();
  if (title) return title;
  if (name === TASK_WORKSPACE_NAME) return getLocale() === "en" ? "Tasks" : "任务目录";
  return folderNameFromPath(entry?.path) || name;
}

/** Compact project badge label for the top island (never exposes raw `lan-uuid::` keys). */
export function islandProjectLabel(name: string, doc: WorkspaceDoc | null): string {
  const entry = doc?.workspaces[name];
  const title = entry?.title?.trim();
  const host = entry?.hostLabel?.trim();
  const cleanHost = host && !/^lan-[0-9a-f-]{8,}/i.test(host) ? host : "";
  const shown = projectDisplayLabel(name, doc);
  if (title || shown !== name) return cleanHost ? `${cleanHost} · ${shown}` : shown;
  const sep = name.indexOf("::");
  if (sep > 0) {
    const remoteProject = name.slice(sep + 2).trim();
    if (remoteProject) return cleanHost ? `${cleanHost} · ${remoteProject}` : remoteProject;
  }
  return cleanHost ? `${cleanHost} · ${name}` : name;
}

export function defaultWorkspaceName(doc: WorkspaceDoc | null): string | null {
  if (!doc) return null;
  const active = doc.active?.trim();
  if (active && doc.workspaces[active]) return active;
  const names = Object.keys(doc.workspaces).sort();
  return names[0] ?? null;
}

/** Default workspace for general scheduled / background tasks (`task` when present). */
export function taskWorkspaceName(doc: WorkspaceDoc | null): string | null {
  if (doc?.workspaces[TASK_WORKSPACE_NAME]) return TASK_WORKSPACE_NAME;
  return defaultWorkspaceName(doc);
}

export type SessionWorkspaceGroup = {
  name: string | null;
  label: string;
  sessions: ChatSession[];
};

/** Sidebar bucket for a chat: task sessions group under `task` while keeping their real workspaceName. */
export function sessionSidebarWorkspaceName(
  session: ChatSession,
  doc: WorkspaceDoc | null,
): string | null {
  if (isTaskSession(session) && doc?.workspaces[TASK_WORKSPACE_NAME]) {
    return TASK_WORKSPACE_NAME;
  }
  return sessionWorkspaceName(session, doc);
}

/** Sidebar order: named workspaces (sorted), then chats without a registered project. */
export function groupSessionsByWorkspace(
  sessions: ChatSession[],
  doc: WorkspaceDoc | null,
  labelForMissing: string,
): SessionWorkspaceGroup[] {
  const buckets = new Map<string | null, ChatSession[]>();
  for (const session of sessions) {
    const name = sessionSidebarWorkspaceName(session, doc);
    const list = buckets.get(name) ?? [];
    list.push(session);
    buckets.set(name, list);
  }
  const named = [...buckets.keys()]
    .filter((k): k is string => k != null)
    .sort((a, b) => a.localeCompare(b));
  const groups: SessionWorkspaceGroup[] = named.map((name) => ({
    name,
    label: projectDisplayLabel(name, doc),
    sessions: (buckets.get(name) ?? []).sort((a, b) => b.updatedAt - a.updatedAt),
  }));
  const loose = buckets.get(null);
  if (loose?.length) {
    groups.push({
      name: null,
      label: labelForMissing,
      sessions: loose.sort((a, b) => b.updatedAt - a.updatedAt),
    });
  }
  return groups;
}

/** Cursor-style sidebar: every registered project row, even with zero chats. */
export function listProjectGroupsForSidebar(
  sessions: ChatSession[],
  doc: WorkspaceDoc | null,
  labelForMissing: string,
): SessionWorkspaceGroup[] {
  const fromSessions = groupSessionsByWorkspace(sessions, doc, labelForMissing);
  if (!doc || Object.keys(doc.workspaces).length === 0) {
    return fromSessions;
  }
  const sessionMap = new Map(
    fromSessions.filter((g) => g.name != null).map((g) => [g.name!, g.sessions]),
  );
  const names = orderedProjectNames(doc);
  const groups: SessionWorkspaceGroup[] = names.map((name) => ({
    name,
    label: projectDisplayLabel(name, doc),
    sessions: (sessionMap.get(name) ?? []).sort((a, b) => b.updatedAt - a.updatedAt),
  }));
  const loose = fromSessions.find((g) => g.name === null);
  if (loose?.sessions.length) {
    groups.push(loose);
  }
  return groups;
}

export function parentDirectoryForPicker(projectPath: string): string | undefined {
  const normalized = projectPath.trim().replace(/\\/g, "/");
  if (!normalized) return undefined;
  const idx = normalized.lastIndexOf("/");
  if (idx <= 0) return undefined;
  return normalized.slice(0, idx);
}
