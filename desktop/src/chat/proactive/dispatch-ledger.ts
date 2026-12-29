/** Lightweight ledger mapping dispatched task session IDs to their BrainConfig routing decision. */

import type {
  DispatchDecision,
  DispatchRequest,
  DispatchTaskKind,
  SpecialistSlot,
} from "../../ipc";
import type { ProposalCategory } from "./types";

const LEDGER_KEY = "agent-doctor.proactive.dispatch-ledger.v1";
const MAX_ENTRIES = 60;

export interface DispatchDecisionRecord {
  sessionId: string;
  taskKind: DispatchTaskKind;
  runtime: string;
  slotId?: string | null;
  roleLabel?: string | null;
  reason: string;
  fellBack: boolean;
  decidedAtMs: number;
}

let memoryLedger: DispatchDecisionRecord[] | null = null;

function readLedger(): DispatchDecisionRecord[] {
  if (memoryLedger) return memoryLedger;
  try {
    if (typeof localStorage !== "undefined") {
      const raw = localStorage.getItem(LEDGER_KEY);
      if (raw) {
        const parsed = JSON.parse(raw);
        if (Array.isArray(parsed)) {
          memoryLedger = parsed.filter(
            (item): item is DispatchDecisionRecord =>
              Boolean(item && typeof item.sessionId === "string" && typeof item.runtime === "string"),
          );
          return memoryLedger;
        }
      }
    }
  } catch {
    /* ignore storage errors */
  }
  memoryLedger = [];
  return memoryLedger;
}

function writeLedger(entries: DispatchDecisionRecord[]): void {
  const capped = entries.slice(0, MAX_ENTRIES);
  memoryLedger = capped;
  try {
    if (typeof localStorage !== "undefined") {
      localStorage.setItem(LEDGER_KEY, JSON.stringify(capped));
    }
  } catch {
    /* ignore storage errors */
  }
}

export function proposalCategoryToTaskKind(category?: ProposalCategory | null): DispatchTaskKind {
  switch (category) {
    case "project":
      return "coding";
    case "knowledge":
    case "memory":
      return "research";
    case "skill":
      return "ops";
    default:
      return "general";
  }
}

export function resolveSpecialistLabel(
  slotId?: string | null,
  specialists?: readonly SpecialistSlot[] | null,
): string | null {
  if (!slotId || !specialists?.length) return null;
  const hit = specialists.find((item) => item.id === slotId);
  return hit?.label?.trim() || null;
}

export function buildDispatchRequest(input: {
  taskId: string;
  title: string;
  kind: DispatchTaskKind;
  prompt: string;
  projectPath?: string | null;
  workspaceName?: string | null;
  preferredRuntime?: string | null;
}): DispatchRequest {
  return {
    taskId: input.taskId,
    title: input.title,
    kind: input.kind,
    prompt: input.prompt,
    projectPath: input.projectPath ?? null,
    workspaceName: input.workspaceName ?? null,
    preferredRuntime: input.preferredRuntime || null,
    permission: "confirm_write",
    contextNotes: [],
    browserToolsEnabled: false,
    computerUseEnabled: false,
  };
}

export function recordSessionDispatch(
  sessionId: string,
  taskKind: DispatchTaskKind,
  decision: DispatchDecision,
  roleLabel?: string | null,
  nowMs = Date.now(),
): DispatchDecisionRecord {
  const record: DispatchDecisionRecord = {
    sessionId,
    taskKind,
    runtime: decision.runtime,
    slotId: decision.slotId ?? null,
    roleLabel: roleLabel?.trim() || null,
    reason: decision.reason,
    fellBack: Boolean(decision.fellBack),
    decidedAtMs: nowMs,
  };
  const rest = readLedger().filter((item) => item.sessionId !== sessionId);
  writeLedger([record, ...rest]);
  return record;
}

export function getSessionDispatch(sessionId: string): DispatchDecisionRecord | null {
  if (!sessionId) return null;
  return readLedger().find((item) => item.sessionId === sessionId) ?? null;
}

export function resetDispatchLedgerForTest(): void {
  memoryLedger = [];
  try {
    if (typeof localStorage !== "undefined") {
      localStorage.removeItem(LEDGER_KEY);
    }
  } catch {
    /* ignore */
  }
}
