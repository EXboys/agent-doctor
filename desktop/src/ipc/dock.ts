import { invoke } from "@tauri-apps/api/core";

export interface DockCompanionState {
  activeRuntime: string | null;
  askVisible: boolean;
  mainVisible: boolean;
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

export function dockResize(height: number): Promise<void> {
  return invoke("dock_resize_command", { height });
}

export function dockSnapEdge(): Promise<void> {
  return invoke("dock_snap_edge_command");
}

export function markFirstRunDone(): Promise<void> {
  return invoke("mark_first_run_done_command");
}
