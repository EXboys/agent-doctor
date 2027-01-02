import type { ModeStatus, ModeSwitchReport, WindowSizeReport } from "../types";
import { invoke } from "@tauri-apps/api/core";

export function getModeStatus(): Promise<ModeStatus> {
  return invoke("get_mode_status_command");
}

export function getProductEdition(): Promise<string> {
  return invoke("get_product_edition_command");
}

export function switchToPersonalMode(args: {
  providerId?: string | null;
  withBrowserMcp?: boolean | null;
}): Promise<ModeSwitchReport> {
  return invoke("switch_to_personal_mode_command", args);
}

export function switchToTeamMode(args: {
  withBrowserMcp?: boolean | null;
}): Promise<ModeSwitchReport> {
  return invoke("switch_to_team_mode_command", args);
}

export function getAppLocale(): Promise<string | null> {
  return invoke("get_app_locale_command");
}

export function setAppLocale(locale: string): Promise<void> {
  return invoke("set_app_locale_command", { locale });
}

/** Match the native toolbox chrome to the shared Light / Dark / System theme. */
export function setAppTheme(preference: string): Promise<void> {
  return invoke("set_app_theme_command", { preference });
}

export function quitPromptPending(): Promise<boolean> {
  return invoke("quit_prompt_pending_command");
}

export function dismissQuitPrompt(): Promise<void> {
  return invoke("dismiss_quit_prompt_command");
}

export function confirmAppQuit(): Promise<void> {
  return invoke("confirm_app_quit_command");
}

/** TEMP: webview debug trace for the doctor fold investigation. */
export function adDebug(line: string): Promise<void> {
  void invoke("ad_debug_write_command", { line }).catch(() => {});
  return Promise.resolve();
}

/** TEMP: dump the live transcript DOM for offline replay of the fold layout. */
export async function adDebugDump(logHtml: string): Promise<void> {
  await invoke("ad_debug_dump_command", { logHtml }).catch(() => {});
}

export function openAskWindow(args: { runtime?: string | null }): Promise<void> {
  return invoke("open_ask_window_command", args);
}

export function closeAskWindow(args: { destroy?: boolean | null }): Promise<void> {
  return invoke("close_ask_window_command", args);
}

export function openResourcesWindow(args: { section?: string | null }): Promise<void> {
  return invoke("open_resources_window_command", args);
}

export function closeResourcesWindow(args: { destroy?: boolean | null }): Promise<void> {
  return invoke("close_resources_window_command", args);
}

export function hideMainWindow(): Promise<void> {
  return invoke("hide_main_window_command");
}

export function companionWindowsState(): Promise<{ main: boolean; resources: boolean; ask?: boolean }> {
  return invoke("companion_windows_state_command");
}

export function openDiagnoseWindow(args: { runtime?: string | null }): Promise<void> {
  return invoke("open_diagnose_window_command", args);
}

/** Open the local exo compute board in an in-app window (downloads / devices). */
export function openClusterBoardWindow(args: { url: string }): Promise<void> {
  return invoke("open_cluster_board_window_command", args);
}

export function openLlamaBoardWindow(): Promise<void> {
  return invoke("open_llama_board_window_command");
}

export function closeDiagnoseWindow(args: { destroy?: boolean | null }): Promise<void> {
  return invoke("close_diagnose_window_command", args);
}

export function focusMainTab(args: { tab?: string | null }): Promise<void> {
  return invoke("focus_main_tab_command", args);
}

export function resizeMainWindow(args: {
  width?: number | null;
  height?: number | null;
}): Promise<WindowSizeReport> {
  return invoke("resize_main_window_command", args);
}

export interface UiThemePalette {
  bg?: string | null;
  panel?: string | null;
  side_bg?: string | null;
  composer_bg?: string | null;
  text?: string | null;
  muted?: string | null;
  accent?: string | null;
  user_bubble?: string | null;
}

export interface UiAppearanceTokens {
  light: UiThemePalette;
  dark: UiThemePalette;
  radius_px?: number | null;
  font_scale?: number | null;
}

export interface UiLayoutPrefs {
  side_width_px?: number | null;
  content_width_px?: number | null;
  density?: "compact" | "comfortable" | "spacious" | null;
}

export interface UiSettingsNavEntry {
  visible: boolean;
  order: number;
}

export interface UiSettingsItemEntry {
  visible: boolean;
  order: number;
}

export interface UiSettingsShell {
  nav: Record<string, UiSettingsNavEntry>;
  items: Record<string, UiSettingsItemEntry>;
}

export interface UiCustomization {
  schema_version: number;
  base_app_version: string;
  appearance: UiAppearanceTokens;
  layout: UiLayoutPrefs;
  settings: UiSettingsShell;
  copy_zh: Record<string, string>;
  copy_en: Record<string, string>;
}

export interface UiCustomIntent {
  timestamp_ms: number;
  app_version: string;
  user_prompt: string;
  summary: string;
  changed_fields: string[];
}

export interface UiFieldConflict {
  field: string;
  base_value: string;
  user_value: string;
  incoming_value: string;
}

export interface PendingUiUpdate {
  from_version: string;
  to_version: string;
  baseline: UiCustomization;
  user: UiCustomization;
  incoming: UiCustomization;
  auto_merged: UiCustomization;
  conflicts: UiFieldConflict[];
  agent_draft?: UiCustomization | null;
  agent_summary?: string | null;
}

export interface UiCustomState {
  active: UiCustomization;
  has_customization: boolean;
  intents: UiCustomIntent[];
  undo_count: number;
  pending_update?: PendingUiUpdate | null;
  recovery_notice?: string | null;
  user_css?: string;
  user_css_enabled?: boolean;
}

export interface AgentCustomizeResult {
  state: UiCustomState;
  summary: string;
}

export function uiCustomLoad(official: UiCustomization): Promise<UiCustomState> {
  return invoke("ui_custom_load_command", { official });
}

export function uiCustomSave(
  official: UiCustomization,
  next: UiCustomization,
  userPrompt?: string | null,
  summary?: string | null,
): Promise<UiCustomState> {
  return invoke("ui_custom_save_command", {
    official,
    next,
    userPrompt: userPrompt ?? null,
    summary: summary ?? null,
  });
}

export function uiCustomApplyPrompt(
  official: UiCustomization,
  current: UiCustomization,
  prompt: string,
  locale?: string | null,
): Promise<AgentCustomizeResult> {
  return invoke("ui_custom_apply_prompt_command", {
    official,
    current,
    prompt,
    locale: locale ?? null,
  });
}

export function uiCustomAgentMerge(locale?: string | null): Promise<PendingUiUpdate> {
  return invoke("ui_custom_agent_merge_command", { locale: locale ?? null });
}

export function uiCustomResolveUpdate(
  choice: "keep_user" | "use_incoming" | "apply_draft",
): Promise<UiCustomState> {
  return invoke("ui_custom_resolve_update_command", { choice });
}

export function uiCustomUndo(official: UiCustomization): Promise<UiCustomState> {
  return invoke("ui_custom_undo_command", { official });
}

export function uiCustomReset(official: UiCustomization): Promise<UiCustomState> {
  return invoke("ui_custom_reset_command", { official });
}

export function uiCustomSaveUserCss(
  official: UiCustomization,
  css: string,
  userPrompt?: string | null,
): Promise<UiCustomState> {
  return invoke("ui_custom_save_user_css_command", { official, css, userPrompt: userPrompt ?? null });
}

export function uiCustomSetUserCssEnabled(
  official: UiCustomization,
  enabled: boolean,
): Promise<UiCustomState> {
  return invoke("ui_custom_set_user_css_enabled_command", { official, enabled });
}

export function uiCustomClearUserCss(official: UiCustomization): Promise<UiCustomState> {
  return invoke("ui_custom_clear_user_css_command", { official });
}

/** User quick commands from ~/.agent-doctor/custom/commands/*.md (raw, normalize before use). */
export function listCustomCommands(): Promise<unknown> {
  return invoke("list_custom_commands_command");
}

/** Open the custom commands folder in the file manager (created if missing). */
export function openCustomCommandsDir(): Promise<void> {
  return invoke("open_custom_commands_dir_command");
}
