import { invoke } from "@tauri-apps/api/core";

/** 最近屏幕记忆的开关与偏好（与后端 desktop-context.json 对应）。 */
export type DesktopContextPrefs = {
  enabled: boolean;
  paused: boolean;
  retention_minutes: number;
  allow_visual: boolean;
  exclude_apps: string[];
  generation: number;
};

export type DesktopContextStatus = {
  prefs: DesktopContextPrefs;
  supported: boolean;
  accessibility_trusted: boolean;
  screen_capture_trusted: boolean;
  collector_running: boolean;
  snapshot_count: number;
};

export function desktopContextGetStatus(): Promise<DesktopContextStatus> {
  return invoke("desktop_context_get_status_command");
}

export function desktopContextSetEnabled(enabled: boolean): Promise<DesktopContextStatus> {
  return invoke("desktop_context_set_enabled_command", { enabled });
}

export function desktopContextSetPaused(paused: boolean): Promise<DesktopContextStatus> {
  return invoke("desktop_context_set_paused_command", { paused });
}

export function desktopContextSetRetention(minutes: number): Promise<DesktopContextStatus> {
  return invoke("desktop_context_set_retention_command", { minutes });
}

export function desktopContextSetAllowVisual(allow: boolean): Promise<DesktopContextStatus> {
  return invoke("desktop_context_set_allow_visual_command", { allow });
}

export function desktopContextSetExcludeApps(apps: string[]): Promise<DesktopContextStatus> {
  return invoke("desktop_context_set_exclude_apps_command", { apps });
}

export function desktopContextClearHistory(): Promise<DesktopContextStatus> {
  return invoke("desktop_context_clear_history_command");
}
