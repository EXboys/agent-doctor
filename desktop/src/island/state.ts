import type { IslandPending, IslandProactivePlan, IslandRow, IslandView } from "./track";
import type { SessionStore } from "../chat/types";
import type { WorkspaceDoc } from "../ask-resources";
import type { TaskRun } from "../types";

export type ShotStatus = "" | "sent" | "queued" | "busy" | "failed";

export type ShotCardState = {
  paths: string[];
  phase: "compose" | "sent";
  text: string;
  shown: string;
  sessionId: string;
  status: ShotStatus;
};

export type IslandFeedRow = IslandRow;

export type IslandOption = { label: string; description: string };

export type IslandQuestion = {
  question: string;
  options: IslandOption[];
  multiSelect: boolean;
};

export const root = document.querySelector<HTMLElement>("#island");
export const titleEl = document.querySelector<HTMLElement>("#island-title");
export const detailEl = document.querySelector<HTMLElement>("#island-detail");
export const scrollHintEl = document.querySelector<HTMLElement>("#island-scroll-hint");
export const actionsEl = document.querySelector<HTMLElement>("#island-actions");
export const errorEl = document.querySelector<HTMLElement>("#island-error");
export const hideIdleEl = document.querySelector<HTMLInputElement>("#island-hide");
export const backEl = document.querySelector<HTMLButtonElement>("#island-back");
export const screenshotEl = document.querySelector<HTMLButtonElement>("#island-screenshot");
export const shotCardEl = document.querySelector<HTMLElement>("#island-shot-card");
export const SHOT_CAP = 4;
export const SHOT_CHIPS = [
  { label: "chat.screenshotChipDiagnose", prompt: "chat.screenshotChipDiagnosePrompt" },
  { label: "chat.screenshotChipExtract", prompt: "chat.screenshotChipExtractPrompt" },
  { label: "chat.screenshotChipExplain", prompt: "chat.screenshotChipExplainPrompt" },
] as const;
export const READ_MESSAGES = 40;
export const RESULT_MS = 2500;
export const REPLY_MAX_HEIGHT = 120;
export const CHIP_DRAG_SLOP = 5;

export interface IslandState {
  shot: ShotCardState | null;
  shotError: string;
  shotSending: boolean;
  hoverTimer: number;
  pointerInside: boolean;
  renderedRequest: string;
  sending: boolean;
  feedSig: string;
  openRowId: string;
  lastRows: IslandFeedRow[];
  taskRuns: TaskRun[];
  taskRunsVersion: number;
  activePending: IslandPending | null;
  activeProactivePlan: IslandProactivePlan | null;
  proactiveResult: { planId: string; text: string; ok: boolean; until: number } | null;
  proactiveResultTimer: number;
  lastResult: { rowId: string; text: string; short: string; ok: boolean; until: number } | null;
  resultTimer: number;
  cachedStore: SessionStore | null;
  cachedStoreRaw: string;
  cachedWorkspaceDoc: WorkspaceDoc | null;
  cachedWorkspaceStamp: string;
  backingRefreshInFlight: boolean;
  lastBackingRefreshAt: number;
  snappedRowId: string;
  expandedReplyId: string;
  lastView: IslandView | null;
  reportedHeight: number;
  shotZoomedPath: string;
}

export const islandState: IslandState = {
  shot: null,
  shotError: "",
  shotSending: false,
  hoverTimer: 0,
  pointerInside: false,
  renderedRequest: "",
  sending: false,
  feedSig: "",
  openRowId: "",
  lastRows: [],
  taskRuns: [],
  taskRunsVersion: -1,
  activePending: null,
  activeProactivePlan: null,
  proactiveResult: null,
  proactiveResultTimer: 0,
  lastResult: null,
  resultTimer: 0,
  cachedStore: null,
  cachedStoreRaw: "",
  cachedWorkspaceDoc: null,
  cachedWorkspaceStamp: "",
  backingRefreshInFlight: false,
  lastBackingRefreshAt: 0,
  snappedRowId: "",
  expandedReplyId: "",
  lastView: null,
  reportedHeight: 0,
  shotZoomedPath: "",
};

export interface IslandHooks {
  render: (view: IslandView) => void;
  reportHeight: () => void;
  syncScrollHint: () => void;
}

export const islandHooks: IslandHooks = {
  render: () => {},
  reportHeight: () => {},
  syncScrollHint: () => {},
};
