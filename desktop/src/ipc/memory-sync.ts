import { invoke } from "@tauri-apps/api/core";

export type MemoryRuntimeTarget = {
  runtime: string;
  label: string;
  targetPath: string;
  fileExists: boolean;
  entryCount: number;
  available: boolean;
  unavailableReason?: string | null;
};

export type MemoryOccurrence = {
  runtime: string;
  runtimeLabel: string;
  sourceLabel: string;
  sourcePath: string;
  heading: string;
  rawText: string;
  normalizedBody: string;
};

export type MemoryEntryStatus = "shared" | "unique" | "diverged";

export type MemoryCompareEntry = {
  id: string;
  heading: string;
  status: MemoryEntryStatus;
  presentIn: string[];
  missingIn: string[];
  occurrences: MemoryOccurrence[];
};

export type MemoryCompareSummary = {
  total: number;
  shared: number;
  unique: number;
  diverged: number;
};

export type AgentMemoryCompareReport = {
  workspaceName?: string | null;
  workspacePath?: string | null;
  runtimes: MemoryRuntimeTarget[];
  entries: MemoryCompareEntry[];
  summary: MemoryCompareSummary;
};

export type MemorySyncItem = {
  entryId: string;
  sourceRuntime: string;
};

export type AgentMemorySyncRequest = {
  workspaceName?: string | null;
  items: MemorySyncItem[];
  targetRuntimes: string[];
};

export type MemorySyncTargetAction = "create" | "update" | "alreadySynced";

export type MemoryDiffLine = {
  kind: "context" | "add" | "remove";
  text: string;
};

export type MemorySyncTargetPreview = {
  runtime: string;
  label: string;
  targetPath: string;
  action: MemorySyncTargetAction;
  appliedEntryIds: string[];
  skippedEntryIds: string[];
  diffLines: MemoryDiffLine[];
};

export type AgentMemorySyncPreview = {
  targets: MemorySyncTargetPreview[];
  hasChanges: boolean;
  backupRootHint: string;
};

export type MemorySyncAppliedTarget = {
  runtime: string;
  label: string;
  targetPath: string;
  action: MemorySyncTargetAction;
  backupPath?: string | null;
  appliedCount: number;
};

export type AgentMemorySyncResult = {
  targets: MemorySyncAppliedTarget[];
};

export function compareAgentMemory(args?: {
  workspaceName?: string | null;
}): Promise<AgentMemoryCompareReport> {
  return invoke("compare_agent_memory_command", {
    workspaceName: args?.workspaceName ?? null,
  });
}

export function previewAgentMemorySync(
  request: AgentMemorySyncRequest,
): Promise<AgentMemorySyncPreview> {
  return invoke("preview_agent_memory_sync_command", { request });
}

export function applyAgentMemorySync(
  request: AgentMemorySyncRequest,
): Promise<AgentMemorySyncResult> {
  return invoke("apply_agent_memory_sync_command", { request });
}
