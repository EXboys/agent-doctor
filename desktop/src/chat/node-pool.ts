/** Account node pool state for Ask (surfaced under Model Picker -> 高级). */

import { teamupsComputers, type TeamupsComputer } from "../ipc";

let nodes: TeamupsComputer[] = [];
let poolOn = false;
let pickedId = "";
let pollTimer: number | null = null;
const listeners = new Set<() => void>();

function notify(): void {
  for (const fn of listeners) {
    try {
      fn();
    } catch {
      /* ignore listener errors */
    }
  }
}

export function onAskPoolChange(fn: () => void): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

export function askPoolNodes(): TeamupsComputer[] {
  return nodes;
}

export function askPoolOn(): boolean {
  return poolOn && nodes.length > 0;
}

export function askPoolComputerId(): string {
  return pickedId;
}

export function askPoolComputerName(): string {
  const found = nodes.find((item) => item.id === pickedId);
  return (found?.name || "").trim();
}

export function setAskPoolTarget(computerId: string): void {
  if (nodes.length === 0) return;
  poolOn = true;
  const trimmed = computerId.trim();
  pickedId = trimmed && nodes.some((item) => item.id === trimmed) ? trimmed : "";
  notify();
}

export function setAskPoolOff(): boolean {
  if (!poolOn) return false;
  poolOn = false;
  notify();
  return true;
}

export async function refreshAskPool(): Promise<void> {
  let next: TeamupsComputer[] = [];
  try {
    const computers = await teamupsComputers();
    next = computers.filter((item) => item.node);
  } catch {
    next = [];
  }
  const prevKey = nodes.map((item) => `${item.id}:${item.name}`).join("|");
  const nextKey = next.map((item) => `${item.id}:${item.name}`).join("|");
  nodes = next;
  let changed = prevKey !== nextKey;
  if (nodes.length === 0 && poolOn) {
    poolOn = false;
    pickedId = "";
    changed = true;
  } else if (pickedId && !nodes.some((item) => item.id === pickedId)) {
    pickedId = "";
    changed = true;
  }
  if (changed) notify();
}

export function bindAskPool(): void {
  void refreshAskPool();
  if (pollTimer === null) {
    pollTimer = window.setInterval(() => {
      void refreshAskPool();
    }, 20_000);
  }
}
