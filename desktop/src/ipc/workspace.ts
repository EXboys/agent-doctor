import type { RemoteDoctorReport, RemoteHostProbeReport, RemoteHostRow, RemoteHostsDocument, RemoteProjectRow, WorkspaceDoctorReport, WorkspaceFixReport, WorkspacesDocument } from "../types";
import { invoke } from "@tauri-apps/api/core";

export type WorkspaceStatusReport = {
  active: string | null;
  cwd: string;
  matched_workspace: string | null;
  runtimes: Array<{
    runtime_id: string;
    isolation_tier: string;
    expected: string;
    actual: string;
    aligned: boolean;
    hint: string;
  }>;
};

export function listWorkspaces(): Promise<WorkspacesDocument> {
  return invoke("list_workspaces_command");
}

export type WorkspaceDirEntry = {
  name: string;
  relativePath: string;
  isDir: boolean;
};

export type WorkspaceFilePayload = {
  relativePath: string;
  name: string;
  content: string;
  language: string;
  editable: boolean;
  isImage: boolean;
  absolutePath: string;
  sheets: WorkspaceSheet[] | null;
  sizeBytes: number;
};

export type WorkspaceSheet = {
  name: string;
  rows: string[][];
  truncated: boolean;
};

export function listWorkspaceDir(args: {
  root: string;
  relative?: string | null;
}): Promise<WorkspaceDirEntry[]> {
  return invoke("list_workspace_dir_command", args);
}

export function readWorkspaceFile(args: {
  root: string;
  relative: string;
}): Promise<WorkspaceFilePayload> {
  return invoke("read_workspace_file_command", args);
}

/** `external` means `relativePath` is an absolute path outside the project. */
export type WorkspaceMatch = { relativePath: string; isDir: boolean; external: boolean };

export function findWorkspacePath(args: {
  root: string;
  query: string;
}): Promise<WorkspaceMatch | null> {
  return invoke("find_workspace_path_command", args);
}

export function writeWorkspaceFile(args: {
  root: string;
  relative: string;
  content: string;
}): Promise<void> {
  return invoke("write_workspace_file_command", args);
}

export type KnowledgePage = {
  path: string;
  title: string;
  modifiedMs: number;
  category?: string | null;
};

export type KnowledgeImport = {
  root: string;
  sources: string[];
  files: number;
  skipped: number;
  unreadable: number;
};

export type KnowledgeContext = {
  wiki: string;
  index: string;
  full?: string | null;
  /** Uploaded files that are not wiki pages yet. */
  rawDir?: string | null;
};

/** `projectPath` null means the global knowledge base in the home folder. */
export function knowledgePages(args: {
  projectPath: string | null;
}): Promise<{ root: string; pages: KnowledgePage[] }> {
  return invoke("knowledge_pages_command", args);
}

export function knowledgeSaveOrder(args: {
  projectPath: string | null;
  category: string;
  pagePaths: string[];
  movedPath?: string | null;
}): Promise<void> {
  return invoke("knowledge_save_order_command", args);
}

export function knowledgeReadPage(args: { projectPath: string | null; path: string }): Promise<string> {
  return invoke("knowledge_read_page_command", args);
}

export function knowledgeReadRules(args: { projectPath: string | null }): Promise<string> {
  return invoke("knowledge_read_rules_command", args);
}

export function knowledgePrepare(args: { projectPath: string | null }): Promise<string> {
  return invoke("knowledge_prepare_command", args);
}

export function knowledgeImport(args: { projectPath: string | null; paths: string[] }): Promise<KnowledgeImport> {
  return invoke("knowledge_import_command", args);
}

export function knowledgeAddSource(args: {
  projectPath: string | null;
  name: string;
  content: string;
}): Promise<KnowledgeImport> {
  return invoke("knowledge_add_source_command", args);
}

export function knowledgeSavePage(args: {
  projectPath: string | null;
  path: string;
  content: string;
}): Promise<void> {
  return invoke("knowledge_save_page_command", args);
}

export function knowledgeDeletePage(args: { projectPath: string | null; path: string }): Promise<void> {
  return invoke("knowledge_delete_page_command", args);
}

export function knowledgeClear(args: { projectPath: string | null }): Promise<void> {
  return invoke("knowledge_clear_command", args);
}

export function knowledgeContext(args: { projectPath: string | null }): Promise<KnowledgeContext | null> {
  return invoke("knowledge_context_command", args);
}

export type KnowledgeSyncReport = {
  state: "synced" | "off" | "signed_out" | "too_big" | "held" | "failed" | "idle" | string;
  syncedAtMs: number | null;
  detail: string;
};

/** Upload and download one knowledge folder for the signed-in account. */
export function knowledgeSync(args: { projectPath: string | null }): Promise<KnowledgeSyncReport> {
  return invoke("knowledge_sync_command", args);
}

export function initWorkspace(args: {
  path: string;
  name?: string | null;
  gitRoot: boolean;
  /** When true (default), switch global default project after register — main window flow. */
  activate?: boolean | null;
}): Promise<{ name: string; skipped_links?: string[] }> {
  return invoke("init_workspace_command", args);
}

export function useWorkspace(args: { name: string }): Promise<void> {
  return invoke("use_workspace_command", args);
}

/** Take a project off the list. The folder on disk stays. */
export function setWorkspaceTitle(args: { name: string; title: string }): Promise<WorkspacesDocument> {
  return invoke("set_workspace_title_command", args);
}

export function removeWorkspace(args: { name: string }): Promise<void> {
  return invoke("remove_workspace_command", args);
}

export function workspaceStatus(): Promise<WorkspaceStatusReport> {
  return invoke("workspace_status_command");
}

export function workspaceDoctor(): Promise<WorkspaceDoctorReport> {
  return invoke("workspace_doctor_command");
}

export function workspaceFix(args: { migrateClaudeMcp: boolean }): Promise<WorkspaceFixReport> {
  return invoke("workspace_fix_command", args);
}

export function listRemoteHosts(): Promise<RemoteHostsDocument> {
  return invoke("list_remote_hosts_command");
}

export function listRemoteHostRows(): Promise<RemoteHostRow[]> {
  return invoke("list_remote_host_rows_command");
}

export function listRemoteProjects(): Promise<RemoteProjectRow[]> {
  return invoke("list_remote_projects_command");
}

export function bootstrapRemoteHost(args: {
  id: string;
  hostname: string;
  user: string;
  port: number;
  password: string;
}): Promise<RemoteHostsDocument> {
  return invoke("bootstrap_remote_host_command", args);
}

export function addRemoteHost(args: {
  id: string;
  sshConfigHost: string;
}): Promise<RemoteHostsDocument> {
  return invoke("add_remote_host_command", args);
}

export function addRemoteProject(args: {
  host: string;
  name: string;
  path: string;
  runtimes: string[];
}): Promise<void> {
  return invoke("add_remote_project_command", args);
}

export function removeRemoteHost(args: { id: string }): Promise<void> {
  return invoke("remove_remote_host_command", args);
}

export function removeRemoteProject(args: { host: string; name: string }): Promise<void> {
  return invoke("remove_remote_project_command", args);
}

export function probeRemoteHost(args: { id: string }): Promise<RemoteHostProbeReport> {
  return invoke("probe_remote_host_command", args);
}

export function runRemoteDoctor(args: {
  target: string;
  runtime?: string | null;
}): Promise<RemoteDoctorReport> {
  return invoke("run_remote_doctor_command", args);
}

export function nearbySharing(): Promise<boolean> {
  return invoke("nearby_sharing_command");
}

export function setNearbySharing(args: { enabled: boolean }): Promise<void> {
  return invoke("set_nearby_sharing_command", args);
}

export function thisComputerName(): Promise<string> {
  return invoke("this_computer_name_command");
}

export function listNearbyComputers(): Promise<
  Array<{ id: string; name: string; addr: string; port: number; account?: string }>
> {
  return invoke("list_nearby_computers_command");
}

export function pendingNearbyAsks(): Promise<Array<{ id: string; name: string }>> {
  return invoke("pending_nearby_asks_command");
}

export function answerNearbyAsk(args: { id: string; allow: boolean }): Promise<void> {
  return invoke("answer_nearby_ask_command", args);
}

export function useNearbyComputer(args: {
  id: string;
}): Promise<import("../types").LinkConnectReport> {
  return invoke("use_nearby_computer_command", args);
}

export type AccountComputerRow = {
  id: string;
  name: string;
  connected: boolean;
};

export type AccountLinkStatus = {
  signedIn: boolean;
  sharing: boolean;
  publicIp: string;
  keysReady: boolean;
  computers: AccountComputerRow[];
};

export function setWanShare(args: { enabled: boolean }): Promise<void> {
  return invoke("set_wan_share_command", args);
}

export function accountLinkStatus(): Promise<AccountLinkStatus> {
  return invoke("account_link_status_command");
}

export function connectAccountComputer(args: {
  id: string;
}): Promise<import("../types").LinkConnectReport> {
  return invoke("connect_account_computer_command", args);
}

export function connectLinkedHost(args: { id: string }): Promise<import("../types").LinkConnectReport> {
  return invoke("connect_linked_host_command", args);
}

export function disconnectLinkedHost(args: { id: string }): Promise<void> {
  return invoke("disconnect_linked_host_command", args);
}

export function listLinkedHostStatus(): Promise<import("../types").LinkHostStatus[]> {
  return invoke("list_linked_host_status_command");
}

export function linkedPing(args: {
  hostId: string;
}): Promise<import("../types").LinkHello> {
  return invoke("linked_ping_command", args);
}

export function linkedListWorkspaces(args: {
  hostId: string;
}): Promise<import("../types").LinkWorkspaceRow[]> {
  return invoke("linked_list_workspaces_command", args);
}

export function linkedInitWorkspace(args: {
  hostId: string;
  path: string;
  name?: string | null;
}): Promise<{ name: string; path: string }> {
  return invoke("linked_init_workspace_command", args);
}

export function linkedListDir(args: {
  hostId: string;
  path: string;
}): Promise<import("../types").LinkDirEntry[]> {
  return invoke("linked_list_dir_command", args);
}

export function linkedListProjectDir(args: {
  hostId: string;
  root: string;
  relative?: string | null;
}): Promise<import("../types").LinkDirEntry[]> {
  return invoke("linked_list_project_dir_command", args);
}

export function linkedReadFile(args: {
  hostId: string;
  root: string;
  relative: string;
}): Promise<{
  relative_path: string;
  name: string;
  content: string;
  language: string;
  editable: boolean;
  is_image: boolean;
  absolute_path: string;
  size_bytes: number;
}> {
  return invoke("linked_read_file_command", args);
}

export function linkedWriteFile(args: {
  hostId: string;
  root: string;
  relative: string;
  content: string;
}): Promise<void> {
  return invoke("linked_write_file_command", args);
}

export function linkedAgentPlaces(): Promise<Record<string, string>> {
  return invoke("linked_agent_places_command");
}

export function setLinkedAgentPlace(args: {
  workspaceKey: string;
  place: "local" | "remote";
}): Promise<string> {
  return invoke("set_linked_agent_place_command", args);
}

export function linkedWorkspaceDoctor(args: {
  hostId: string;
}): Promise<import("../types").LinkDoctorSummary> {
  return invoke("linked_workspace_doctor_command", args);
}

export function linkedWorkspaceFix(args: {
  hostId: string;
  migrateClaudeMcp: boolean;
}): Promise<import("../types").LinkFixSummary> {
  return invoke("linked_workspace_fix_command", {
    hostId: args.hostId,
    migrateClaudeMcp: args.migrateClaudeMcp,
  });
}

export type TaskBackupInfo = {
  files: Array<{ path: string; kind: "added" | "edited" | "deleted" }>;
  changedSince: string[];
  uncertain: boolean;
  restored: boolean;
  expiresAtMs: number;
};

export function taskBackupCreate(projectPath: string, sessionId: string): Promise<void> {
  return invoke("task_backup_create_command", { projectPath, sessionId });
}

export function taskBackupFinish(sessionId: string): Promise<void> {
  return invoke("task_backup_finish_command", { sessionId });
}

export function taskBackupInfo(sessionId: string): Promise<TaskBackupInfo | null> {
  return invoke("task_backup_info_command", { sessionId });
}

export function taskBackupRestore(sessionId: string, acceptChanges: boolean): Promise<void> {
  return invoke("task_backup_restore_command", { sessionId, acceptChanges });
}
