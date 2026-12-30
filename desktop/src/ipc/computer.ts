import { invoke } from "@tauri-apps/api/core";

export type ComputerUseAccess = {
  platform: "macos" | "windows" | "linux" | string;
  trusted: boolean;
  /** `accessibility`, `screen`, or `none`. */
  step: string;
  settings_url: string | null;
};

/** Grants still required to operate this computer. Windows has no extra switch. */
export function computerUseAccess(): Promise<ComputerUseAccess> {
  return invoke("computer_use_access_command");
}

/** macOS shows its own allow dialog and opens Accessibility. */
export function computerUsePrompt(): Promise<boolean> {
  return invoke("computer_use_prompt_command");
}

export type ComputerMode = "drive" | "background" | "guide" | "dry-run";

export type ComputerPrivacy = {
  use_default_excludes: boolean;
  exclude_apps: string[];
  strict_single_app: boolean;
};

export type ComputerCompanion = {
  enabled: boolean;
  mouse_takeover: boolean;
};

export type AppNotesConfig = {
  enabled: boolean;
  apps: Record<string, string[]>;
};

export type ReadinessProblem = {
  id: string;
  label: string;
  summary: string;
  settings_url: string | null;
  requires_restart: boolean;
};

export type ComputerReadiness = {
  platform: string;
  checked_at_ms: number;
  mode: ComputerMode;
  accessibility: boolean;
  screen_recording: boolean;
  input_monitoring: boolean;
  ready: boolean;
  problems: ReadinessProblem[];
};

export function computerGetMode(): Promise<ComputerMode> {
  return invoke("computer_get_mode");
}

export type SetComputerModeResult = {
  mode: ComputerMode;
  effective_mode: ComputerMode;
  env_override: boolean;
};

export function computerSetMode(mode: ComputerMode): Promise<SetComputerModeResult> {
  return invoke("computer_set_mode", { mode });
}

export function computerGetCompanion(): Promise<ComputerCompanion> {
  return invoke("computer_get_companion");
}

export function computerSetCompanion(
  companion: ComputerCompanion,
): Promise<{ companion: ComputerCompanion }> {
  return invoke("computer_set_companion", { companion });
}

export type ComputerPhase =
  | "idle"
  | "thinking"
  | "looking"
  | "working"
  | "paused"
  | "done"
  | "error";

export type ComputerStep = {
  id: number;
  tool: string;
  label: string;
  status: "doing" | "done" | "error";
  phase: ComputerPhase;
  atMs: number;
};

export type ComputerLiveState = {
  armed: boolean;
  mode: ComputerMode;
  phase: ComputerPhase;
  reason: "esc" | "takeover" | null;
  startedAtMs: number | null;
  steps: ComputerStep[];
  companionEnabled?: boolean;
  mouseTakeover?: boolean;
};

export function computerLiveState(): Promise<ComputerLiveState> {
  return invoke("computer_live_state");
}

export function computerStopRuns(): Promise<number> {
  return invoke("computer_stop_runs");
}

export function computerGetPrivacy(): Promise<ComputerPrivacy> {
  return invoke("computer_get_privacy");
}

export function computerSetPrivacy(privacy: ComputerPrivacy): Promise<{ privacy: ComputerPrivacy }> {
  return invoke("computer_set_privacy", { privacy });
}

export function computerGetReadiness(): Promise<ComputerReadiness> {
  return invoke("computer_get_readiness");
}

export function computerGetAppNotes(): Promise<AppNotesConfig> {
  return invoke("computer_get_app_notes");
}

export function computerAddAppNote(app: string, note: string): Promise<AppNotesConfig> {
  return invoke("computer_add_app_note", { app, note });
}

export function computerRemoveAppNote(app: string, index: number): Promise<AppNotesConfig> {
  return invoke("computer_remove_app_note", { app, index });
}

export function computerClearAppHints(): Promise<void> {
  return invoke("computer_clear_app_hints");
}

export type ComputerSkillDraftItem = {
  app: string;
  slug: string;
  preview: string;
};

export function computerListSkillDrafts(): Promise<ComputerSkillDraftItem[]> {
  return invoke("computer_list_skill_drafts");
}

export function computerSaveSkillDraft(app: string): Promise<string> {
  return invoke("computer_save_skill_draft", { app });
}

export type SavedComputerSkillItem = {
  slug: string;
  title: string;
  preview: string;
  steps: string[];
  shortcuts: string[];
  surfaces: string[];
  params: string[];
  content: string;
};

export function computerListSavedSkills(): Promise<SavedComputerSkillItem[]> {
  return invoke("computer_list_saved_skills");
}

export function computerDeleteSavedSkill(slug: string): Promise<void> {
  return invoke("computer_delete_saved_skill", { slug });
}

export type WhisperLocalConfig = {
  enabled: boolean;
  base_url: string;
  language?: string | null;
};

export function computerGetWhisperLocal(): Promise<WhisperLocalConfig> {
  return invoke("computer_get_whisper_local");
}

export function computerSetWhisperLocal(
  config: WhisperLocalConfig,
): Promise<{ whisper_local: WhisperLocalConfig }> {
  return invoke("computer_set_whisper_local", { config });
}

export function computerProbeWhisperLocal(): Promise<string> {
  return invoke("computer_probe_whisper_local");
}

export type ComputerClockRecord = {
  ts_ms: number;
  source: string;
  tool: string;
  mode: string;
  ok: boolean;
  observe_ms?: number | null;
  transport_ms?: number | null;
  infer_ms?: number | null;
  dispatch_ms?: number | null;
  app_ms?: number | null;
  feedback_ms?: number | null;
  total_ms: number;
};

export function computerRecentClocks(limit?: number): Promise<ComputerClockRecord[]> {
  return invoke("computer_recent_clocks", { limit });
}
