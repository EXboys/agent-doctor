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

export function markFirstRunDone(): Promise<void> {
  return invoke("mark_first_run_done_command");
}
