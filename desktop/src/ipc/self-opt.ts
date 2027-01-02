import { invoke } from "@tauri-apps/api/core";

export type FrontendReleaseStatus = {
  active: string | null;
  lkg: string | null;
  staged_dist: string | null;
  bundled_fallback: boolean;
};

export function frontendReleaseStatus(): Promise<FrontendReleaseStatus> {
  return invoke("frontend_release_status_command");
}

export function frontendReleaseRollbackLkg(): Promise<void> {
  return invoke("frontend_release_rollback_lkg_command");
}

export function frontendReleaseUseBundled(): Promise<void> {
  return invoke("frontend_release_use_bundled_command");
}

export function frontendReleasePublish(distPath?: string | null): Promise<string> {
  return invoke("frontend_release_publish_command", { distPath: distPath ?? null });
}

export function l1ReloadNow(): Promise<void> {
  return invoke("l1_reload_now_command");
}