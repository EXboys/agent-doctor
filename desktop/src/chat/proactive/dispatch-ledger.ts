/**
 * Dispatch ledger mapping dispatched task session IDs to their BrainConfig
 * routing decision. Authoritative storage lives in Rust SQLite (`settings.db`);
 * an in-memory cache keeps synchronous board/drawer reads zero-latency, and
 * legacy `localStorage` data is migrated smoothly on first hydration.
 */

import {
  proactiveDispatchLedgerSave,
  type DispatchDecision,
  type DispatchLedgerEntry,
  type DispatchRequest,
  type DispatchTaskKind,
  type SpecialistSlot,
} from "../../ipc";
import type { ProposalCategory } from "./types";

const LEDGER_KEY = "agent-doctor.proactive.dispatch-ledger.v1";
const MAX_ENTRIES = 60;

export type DispatchDecisionRecord = DispatchLedgerEntry;

let memoryLedger: DispatchDecisionRecord[] | null = null;
let saveToDb: (entries: DispatchDecisionRecord[]) => Promise<unknown> = (entries) =>
  proactiveDispatchLedgerSave(entries);

function readLegacyLocalStorage(): DispatchDecisionRecord[] {
  try {
    if (typeof localStorage !== "undefined") {
      const raw = localStorage.getItem(LEDGER_KEY);
      if (raw) {
        const parsed = JSON.parse(raw);
        if (Array.isArray(parsed)) {
          return parsed.filter(
            (item): item is DispatchDecisionRecord =>
              Boolean(item && typeof item.sessionId === "string" && typeof item.runtime === "string"),
          );
        }
      }
    }
  } catch {
    /* ignore storage errors */
  }
  return [];
}

function mirrorToLocalStorage(entries: DispatchDecisionRecord[]): void {
  try {
    if (typeof localStorage !== "undefined") {
      localStorage.setItem(LEDGER_KEY, JSON.stringify(entries));
    }
  } catch {
    /* ignore storage errors */
  }
}

function normalizeLedger(entries: DispatchDecisionRecord[]): DispatchDecisionRecord[] {
  const sorted = [...entries].sort((a, b) => b.decidedAtMs - a.decidedAtMs);
  const seen = new Set<string>();
  const out: DispatchDecisionRecord[] = [];
  for (const item of sorted) {
    if (!item.sessionId || !item.runtime || seen.has(item.sessionId)) continue;
    seen.add(item.sessionId);
    out.push(item);
    if (out.length >= MAX_ENTRIES) break;
  }
  return out;
}

function readLedger(): DispatchDecisionRecord[] {
  if (memoryLedger) return memoryLedger;
  memoryLedger = normalizeLedger(readLegacyLocalStorage());
  return memoryLedger;
}

function writeLedger(entries: DispatchDecisionRecord[], syncDb = true): void {
  const capped = normalizeLedger(entries);
  memoryLedger = capped;
  mirrorToLocalStorage(capped);
  if (syncDb) {
    void saveToDb(capped).catch(() => {});
  }
}

/**
 * Hydrate in-memory ledger from Rust SQLite (`settings.db`).
 * If SQLite is empty while legacy `localStorage` has entries, migrates them
 * once to SQLite automatically.
 */
export function hydrateDispatchLedgerFromDb(
  dbEntries: DispatchDecisionRecord[],
): { migrated: boolean; count: number } {
  const normalizedDb = normalizeLedger(dbEntries);
  const localEntries = readLedger();
  if (normalizedDb.length === 0 && localEntries.length > 0) {
    memoryLedger = localEntries;
    void saveToDb(localEntries).catch(() => {});
    return { migrated: true, count: localEntries.length };
  }
  // SQLite is authoritative; keep any brand-new in-memory entries recorded before hydration.
  const dbIds = new Set(normalizedDb.map((e) => e.sessionId));
  const pendingLocal = localEntries.filter((e) => !dbIds.has(e.sessionId));
  const merged = normalizeLedger([...pendingLocal, ...normalizedDb]);
  memoryLedger = merged;
  mirrorToLocalStorage(merged);
  if (pendingLocal.length > 0) {
    void saveToDb(merged).catch(() => {});
  }
  return { migrated: false, count: merged.length };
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

export function setDispatchLedgerDbSaverForTest(
  saver?: (entries: DispatchDecisionRecord[]) => Promise<unknown>,
): void {
  saveToDb = saver ?? ((entries) => proactiveDispatchLedgerSave(entries));
}

export function resetDispatchLedgerForTest(): void {
  memoryLedger = null;
  saveToDb = (entries) => proactiveDispatchLedgerSave(entries);
  try {
    if (typeof localStorage !== "undefined") {
      localStorage.removeItem(LEDGER_KEY);
    }
  } catch {
    /* ignore */
  }
}
