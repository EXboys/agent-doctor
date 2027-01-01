import type { WorkspaceDoc } from "../ask-resources";
import type { ChatSession } from "./types";
import type { MessageKey } from "../i18n/en";
import type { OpenSessionReport } from "../types";
import { orderedProjectNames } from "./project-order";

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

/** Local project explicitly bound to this chat. Remote workspaces are never local launch directories. */
export function explicitSessionWorkspacePath(
  session: Pick<ChatSession, "workspaceName">,
  doc: WorkspaceDoc | null,
): string | null {
  const name = session.workspaceName?.trim();
  if (!name || name.includes("::") || !doc) return null;
  if (!Object.prototype.hasOwnProperty.call(doc.workspaces, name)) return null;
  const entry = doc.workspaces[name];
  if (!entry || entry.hostId?.trim()) return null;
  const path = entry.path?.trim();
  if (!path || path.includes("::")) return null;
  return path;
}

/** The sidebar may fall back to another project; opening a native assistant must not. */
export function nativeSessionWorkspace(
  session: Pick<ChatSession, "workspaceName">,
  doc: WorkspaceDoc | null,
): { cwd: string | null; fallbackToActiveWorkspace: false } {
  return {
    cwd: explicitSessionWorkspacePath(session, doc),
    fallbackToActiveWorkspace: false,
  };
}

/** Tell the user to pick a project when either launch method opened without one. */
export function nativeSessionOpenedMessage(
  report: Pick<OpenSessionReport, "method" | "cwd" | "workspace_unbound">,
): MessageKey {
  if (report.workspace_unbound || (report.method === "app" && !report.cwd.trim())) {
    return "chat.terminalOpenedPickProject";
  }
  return "chat.terminalOpened";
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

export type SessionWorkspaceGroup = {
  name: string | null;
  label: string;
  sessions: ChatSession[];
};

/** Sidebar order: named workspaces (sorted), then chats without a registered project. */
export function groupSessionsByWorkspace(
  sessions: ChatSession[],
  doc: WorkspaceDoc | null,
  labelForMissing: string,
): SessionWorkspaceGroup[] {
  const buckets = new Map<string | null, ChatSession[]>();
  for (const session of sessions) {
    const name = sessionWorkspaceName(session, doc);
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

/**
 * Settle chat ownership before a project leaves `workspaces.yaml`.
 *
 * A chat without its own `workspaceName` follows the global active project, so
 * removing a project (which can change `active`) would silently move it. Pin
 * every such chat to the project it resolves to under `docBefore`. Chats that
 * belonged to the removed project are unpinned, matching the old behaviour of
 * letting them fall back to the default project.
 *
 * Call only once the durable chat store is loaded, so chats that live only in
 * the database are not missed. Returns whether any chat changed.
 */
export function settleOwnershipForRemovedWorkspace(
  sessions: Array<Pick<ChatSession, "workspaceName">>,
  removed: string,
  docBefore: WorkspaceDoc | null,
): boolean {
  let changed = false;
  for (const session of sessions) {
    const pinned = session.workspaceName?.trim();
    const effective = pinned || sessionWorkspaceName(session as ChatSession, docBefore);
    if (effective === removed) {
      if (session.workspaceName != null) {
        session.workspaceName = null;
        changed = true;
      }
      continue;
    }
    if (!pinned && effective) {
      session.workspaceName = effective;
      changed = true;
    }
  }
  return changed;
}
