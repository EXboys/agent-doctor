import { invoke } from "@tauri-apps/api/core";

export function publishIslandSnapshot(snapshot: import("../island/track").IslandSnapshot): Promise<void> {
  return invoke("publish_island_snapshot_command", { snapshot });
}

export function islandSetHover(hovering: boolean, sticky = false): Promise<void> {
  return invoke("island_set_hover_command", { hovering, sticky });
}

export function islandRestore(): Promise<void> {
  return invoke("island_restore_command");
}

export function islandPlaceChip(
  label: string,
  x: number,
  y: number,
  commit: boolean,
): Promise<void> {
  return invoke("island_place_chip_command", { label, x, y, commit });
}

/** Follows the held pointer natively; resolves on release with whether the chip moved. */
export function islandFollowDrag(label: string): Promise<boolean> {
  return invoke("island_follow_drag_command", { label });
}

export function islandPin(): Promise<void> {
  return invoke("island_pin_command");
}

export function islandOpenSession(sessionId: string): Promise<void> {
  return invoke("island_open_session_command", { sessionId });
}

export function islandSendText(
  sessionId: string,
  text: string,
  paths?: string[],
): Promise<void> {
  return invoke("island_send_text_command", {
    sessionId,
    text,
    ...(paths && paths.length > 0 ? { paths } : {}),
  });
}

export function islandClearShot(): Promise<void> {
  return invoke("island_clear_shot_command");
}

export function currentIslandShot(): Promise<string[]> {
  return invoke("current_island_shot_command");
}

export function islandShotPreview(path?: string): Promise<string> {
  return invoke("island_shot_preview_command", path ? { path } : {});
}

export function islandForgetShot(path: string): Promise<void> {
  return invoke("island_forget_shot_command", { path });
}

export function islandSetReading(reading: boolean): Promise<void> {
  return invoke("island_set_reading_command", { reading });
}

export function islandSetContentHeight(height: number): Promise<void> {
  return invoke("island_set_content_height_command", { height });
}

export function islandHideWhenIdle(): Promise<boolean> {
  return invoke("island_hide_when_idle_command");
}

export function islandEnabled(): Promise<boolean> {
  return invoke("island_enabled_command");
}

export function islandSetEnabled(enabled: boolean): Promise<void> {
  return invoke("island_set_enabled_command", { enabled });
}

export function islandSetHideWhenIdle(hide: boolean): Promise<void> {
  return invoke("island_set_hide_when_idle_command", { hide });
}

export function islandClaimKeyboard(): Promise<void> {
  return invoke("island_claim_keyboard_command");
}

export function currentIslandView(): Promise<import("../island/track").IslandView> {
  return invoke("current_island_view_command");
}
