import type { HermesSettings, NativeAccountStatus, NativeAccountSwitch, PersonalProviderSetupReport, PersonalProviderStatus, PersonalProviderVerifyReport, PersonalProvidersDocument, ProfilesDocument, SandboxConfig, SubscriptionPoolRow, UsageDayRow, UseProfileReport, VideoConfigDocument } from "../types";
import { invoke } from "@tauri-apps/api/core";
import type { ApplyReport } from "./repair";

export function listSubscriptionPool(): Promise<SubscriptionPoolRow[]> {
  return invoke("list_subscription_pool_command");
}

export function setSubscriptionDisabled(name: string, disabled: boolean): Promise<SubscriptionPoolRow> {
  return invoke("set_subscription_disabled_command", { name, disabled });
}

export function reclaimSubscription(name: string): Promise<SubscriptionPoolRow> {
  return invoke("reclaim_subscription_command", { name });
}

export function setSubscriptionCap(name: string, cap: number | null): Promise<SubscriptionPoolRow> {
  return invoke("set_subscription_cap_command", { name, cap });
}

export function setSubscriptionProxy(name: string, proxy: string | null): Promise<SubscriptionPoolRow> {
  return invoke("set_subscription_proxy_command", { name, proxy });
}

export function startSubscriptionLogin(runtime: string, name: string): Promise<SubscriptionPoolRow> {
  return invoke("start_subscription_login_command", { runtime, name });
}

export function sandboxConfig(): Promise<SandboxConfig> {
  return invoke("sandbox_config_command");
}

export function setSandboxEnabled(on: boolean): Promise<SandboxConfig> {
  return invoke("set_sandbox_enabled_command", { on });
}

export function setSandboxAccount(name: string): Promise<SandboxConfig> {
  return invoke("set_sandbox_account_command", { name });
}

export function saveGeminiKey(args: {
  name: string;
  mode: "api" | "cloud";
  apiKey: string;
  project: string;
  location: string;
}): Promise<SubscriptionPoolRow> {
  return invoke("save_gemini_key_command", args);
}

export function getPersonalProviderStatus(): Promise<PersonalProviderStatus> {
  return invoke("get_personal_provider_status_command");
}

export function listPersonalProviders(): Promise<PersonalProvidersDocument> {
  return invoke("list_personal_providers_command");
}

export function getVideoConfig(): Promise<VideoConfigDocument> {
  return invoke("get_video_config_command");
}

export function selectVideoProvider(providerId: string): Promise<VideoConfigDocument> {
  return invoke("select_video_provider_command", { providerId });
}

export function setVideoModel(model: string): Promise<VideoConfigDocument> {
  return invoke("set_video_model_command", { model });
}

export function verifyVideoKey(): Promise<VideoConfigDocument> {
  return invoke("verify_video_key_command");
}

export function nativeAccountStatus(probe: boolean): Promise<NativeAccountStatus> {
  return invoke("native_account_status_command", { probe });
}

export function refreshSubscriptionModels(runtimeId: string): Promise<string[]> {
  return invoke("refresh_subscription_models_command", { runtimeId });
}

export function useNativeSubscription(runtimeId: string): Promise<NativeAccountSwitch> {
  return invoke("use_native_subscription_command", { runtimeId });
}

export function resignNativeSubscription(runtimeId: string): Promise<NativeAccountSwitch> {
  return invoke("resign_native_subscription_command", { runtimeId });
}

export function signOutNativeSubscription(runtimeId: string): Promise<NativeAccountSwitch> {
  return invoke("sign_out_native_subscription_command", { runtimeId });
}

export function useCurrentService(runtimeId: string): Promise<NativeAccountSwitch> {
  return invoke("use_current_service_command", { runtimeId });
}

export function upsertPersonalProvider(args: {
  id: string | null;
  name: string;
  url: string;
  key: string;
  model: string;
  protocol: string;
  activate: boolean;
}): Promise<PersonalProvidersDocument> {
  return invoke("upsert_personal_provider_command", { args });
}

export function deletePersonalProvider(args: { id: string }): Promise<PersonalProvidersDocument> {
  return invoke("delete_personal_provider_command", args);
}

export function activatePersonalProvider(args: { id: string }): Promise<PersonalProviderSetupReport> {
  return invoke("activate_personal_provider_command", args);
}

export function verifyPersonalProvider(args: {
  url: string;
  key: string;
  protocol: string;
}): Promise<PersonalProviderVerifyReport> {
  return invoke("verify_personal_provider_command", args);
}

export function tokenUsageByDay(args: {
  sinceTs: number;
  tzOffsetSec: number;
}): Promise<UsageDayRow[]> {
  return invoke("token_usage_by_day_command", args);
}

export function applyPersonalProvider(args: {
  url: string;
  key: string;
  model: string;
  protocol: string;
}): Promise<PersonalProviderSetupReport> {
  return invoke("apply_personal_provider_command", args);
}

export function listProfiles(): Promise<ProfilesDocument> {
  return invoke("list_profiles_command");
}

export function useProfile(args: { name: string }): Promise<UseProfileReport> {
  return invoke("use_profile_command", args);
}

export function getHermesModel(): Promise<HermesSettings> {
  return invoke("get_hermes_model_command");
}

export function setHermesModel(args: {
  provider: string;
  model: string;
  baseUrl: string;
  apiKey?: string | null;
}): Promise<ApplyReport> {
  return invoke("set_hermes_model_command", args);
}

export function applyProfileModel(args: {
  profile: string;
  provider: string;
  model: string;
  baseUrl: string;
}): Promise<ApplyReport> {
  return invoke("apply_profile_model_command", args);
}
