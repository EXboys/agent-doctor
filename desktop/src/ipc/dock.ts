import { invoke } from "@tauri-apps/api/core";

export interface DockCompanionState {
  activeRuntime: string | null;
  askVisible: boolean;
  mainVisible: boolean;
}

export interface FrontmostWindowContext {
  appName: string | null;
  windowTitle: string | null;
  selectedText: string | null;
  screenshotPath: string | null;
  screenshotHint: string | null;
}

export interface DockAskPrefillPayload {
  id: number;
  runtime: string | null;
  appName: string | null;
  windowTitle: string | null;
  selectedText: string | null;
  attachmentPaths: string[];
  screenshotHint: string | null;
  source: "context" | "file-drop" | string;
}

export function dockCompanionState(): Promise<DockCompanionState> {
  return invoke("dock_companion_state_command");
}

export function dockToggle(): Promise<boolean> {
  return invoke("dock_toggle_command");
}

export function dockToggleMain(): Promise<boolean> {
  return invoke("dock_toggle_main_command");
}

export function dockSetMainAutofoldHold(held: boolean): Promise<void> {
  return invoke("dock_set_main_autofold_hold_command", { held });
}

export function dockOpenAsk(runtime?: string | null): Promise<void> {
  return invoke("dock_open_ask_command", { runtime: runtime ?? null });
}

export function captureFrontmostContext(): Promise<FrontmostWindowContext> {
  return invoke("capture_frontmost_context_command");
}

export function dockAskWithContext(runtime?: string | null): Promise<FrontmostWindowContext> {
  return invoke("dock_ask_with_context_command", { runtime: runtime ?? null });
}

export function dockDropFiles(runtime: string | null, paths: string[]): Promise<string[]> {
  return invoke("dock_drop_files_command", { runtime, paths });
}

export function takePendingDockPrefill(): Promise<DockAskPrefillPayload | null> {
  return invoke("take_pending_dock_prefill_command");
}

export function dockResize(height: number): Promise<void> {
  return invoke("dock_resize_command", { height });
}

export function dockSnapEdge(): Promise<void> {
  return invoke("dock_snap_edge_command");
}

export function dockDragBegin(generation: number): Promise<void> {
  return invoke("dock_drag_begin_command", { generation });
}

export function dockDragMove(generation: number, x: number, y: number): Promise<void> {
  return invoke("dock_drag_move_command", { generation, x, y });
}

export function dockDragEnd(generation: number, x: number, y: number): Promise<void> {
  return invoke("dock_drag_end_command", { generation, x, y });
}

export function dockDragCancel(generation: number): Promise<void> {
  return invoke("dock_drag_cancel_command", { generation });
}

export function markFirstRunDone(): Promise<void> {
  return invoke("mark_first_run_done_command");
}

export type PreflightHealth = "ok" | "warn" | "error";

export interface RuntimePreflight {
  runtimeId: string;
  displayName: string;
  health: PreflightHealth;
  reason: string;
  repairPreviewAvailable: boolean;
  sources: string[];
}

export interface ProviderCooldownStatus {
  providerId: string;
  providerName: string;
  outage: string;
  remainingMs: number;
}

export interface DockPreflightReport {
  fingerprint: string;
  cached: boolean;
  ok: number;
  warn: number;
  error: number;
  runtimes: RuntimePreflight[];
  cooldowns: ProviderCooldownStatus[];
}

export function dockPreflight(force = true): Promise<DockPreflightReport> {
  return invoke("dock_preflight_command", { force });
}

export function dockOpenRepairPreview(runtime: string): Promise<void> {
  return invoke("dock_open_repair_preview_command", { runtime });
}
