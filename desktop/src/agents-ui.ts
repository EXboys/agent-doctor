import { installsDesktopAndCli, isExperimentalRuntime } from "./agent-catalog-groups";
import { agentBrandIconHtml } from "./agent-brand";
import { t, tRuntimeBlurb, tRuntimeTile, type MessageKey } from "./i18n";
import { escapeHtml } from "./format";
import { appState } from "./app-state";
import { PROVIDER_PRESETS } from "./provider-presets";
import {
  isAskRuntimeId as catalogIsAskRuntimeId,
  isDesktopAppRuntimeId as catalogIsDesktopAppRuntimeId,
  isKnownRuntimeId,
  supportsBrowserMcp as catalogSupportsBrowserMcp,
} from "./runtime-catalog";
import type {
  HermesSettings,
  RepairPreviewResponse,
  RuntimeDoctorResult,
  RuntimeVersionStatus,
} from "./types";

export function isAskRuntimeId(runtimeId: string): boolean {
  return catalogIsAskRuntimeId(runtimeId);
}

/** Desktop app (not Agent Doctor Ask / CLI). Open the product window. */
export function isDesktopAppRuntimeId(runtimeId: string): boolean {
  return catalogIsDesktopAppRuntimeId(runtimeId);
}

/** Its own window is the only place to talk to it. Ask runtimes stay in this app. */
export function opensOwnWindowOnly(runtimeId: string): boolean {
  return isDesktopAppRuntimeId(runtimeId) && !isAskRuntimeId(runtimeId);
}

export function supportsBrowserMcp(runtimeId: string): boolean {
  return catalogSupportsBrowserMcp(runtimeId);
}

export function runtimeClass(id: string): string {
  if (isKnownRuntimeId(id)) {
    return id;
  }
  return "default";
}

const OFFICIAL_PROVIDER_ID = "teamups-official";

function sameService(savedUrl: string, gatewayUrl: string): boolean {
  const left = savedUrl.trim().toLowerCase().replace(/\/+$/, "");
  const right = gatewayUrl.trim().toLowerCase().replace(/\/+$/, "");
  if (!left || !right) return false;
  if (left === right || right.startsWith(`${left}/`) || left.startsWith(`${right}/`)) return true;
  try {
    const savedHost = new URL(left).host;
    const gatewayHost = new URL(right).host;
    if (savedHost !== gatewayHost) return false;
    return (
      savedHost === "api.deepseek.com" ||
      savedHost.endsWith("minimax.cn") ||
      savedHost.endsWith("minimaxi.com") ||
      savedHost.endsWith("minimax.io") ||
      savedHost.endsWith("bigmodel.cn") ||
      savedHost.endsWith("z.ai") ||
      savedHost.includes("dashscope") ||
      savedHost === "api.moonshot.cn" ||
      savedHost.endsWith("volces.com") ||
      savedHost === "qianfan.baidubce.com" ||
      savedHost === "api.siliconflow.cn"
    );
  } catch {
    return false;
  }
}

function providerDisplayName(id: string, name: string): string {
  if (id === OFFICIAL_PROVIDER_ID) return t("personal.officialName");
  const trimmed = name.trim();
  return trimmed || id;
}

function subscriptionServiceRow(runtimeId: string): string {
  const row = appState.nativeAccounts.find(
    (item) => item.runtime_id === runtimeId && item.using_subscription,
  );
  if (!row) return "";
  const account =
    runtimeId === "codex"
      ? t("native.chatgpt")
      : runtimeId === "qoder"
        ? t("native.qoder")
        : runtimeId === "cursor"
          ? t("native.cursor")
          : runtimeId === "workbuddy"
            ? t("native.workbuddy")
            : runtimeId === "zcode"
              ? t("native.zcode")
              : runtimeId === "antigravity"
                ? t("native.antigravity")
                : t("native.claude");
  return metaRow("meta.service", account);
}

/** The service this agent is actually pointed at, in words the person already used. */
function serviceRow(gatewayUrl: string | null | undefined): string {
  const url = gatewayUrl?.trim();
  if (!url) return "";
  const providers = appState.personalProvidersDoc?.providers ?? [];
  const wired = providers.find((item) => sameService(item.url, url));
  const preset = Object.values(PROVIDER_PRESETS).find((item) => sameService(item.url, url));
  const using = wired
    ? providerDisplayName(wired.id, wired.name)
    : preset?.name ?? null;
  const active = providers.find((item) => item.active);
  const selected = active ? providerDisplayName(active.id, active.name) : null;
  if (using && selected && using !== selected) {
    return metaRow(
      "meta.service",
      t("meta.serviceStill", { using, selected }),
      url,
    );
  }
  if (using) {
    return metaRow("meta.service", t("meta.serviceNow", { name: using }), url);
  }
  return metaRow("meta.service", t("meta.serviceCustom"), url);
}

export function metaRow(labelKey: MessageKey, value: string, detailTitle?: string): string {
  const compact = value.replace(/\s*\n\s*/g, " · ");
  const title = detailTitle ?? compact;
  return `
    <div class="meta-row">
      <span class="meta-label">${t(labelKey)}</span>
      <p class="meta-value" title="${escapeHtml(title)}">${escapeHtml(compact)}</p>
    </div>
  `;
}

export function renderVersionCompareRow(
  runtime: RuntimeDoctorResult,
  status: RuntimeVersionStatus | undefined,
): string {
  if (!runtime.installed) {
    return "";
  }
  const localRaw = status?.installed || runtime.version;
  if (!localRaw && !status) {
    return metaRow("meta.version", t("meta.versionChecking"));
  }
  if (!localRaw) {
    return "";
  }

  if (status?.status === "below_minimum") {
    const name = runtimeListName(runtime);
    return `
    <div class="meta-row meta-row-version is-update">
      <span class="meta-label">${t("meta.version")}</span>
      <div class="meta-version-block">
        <p class="meta-value">${escapeHtml(t("meta.versionTooOld", { name }))}</p>
        <p class="meta-version-hint">${escapeHtml(t("meta.versionTooOldNext"))}</p>
      </div>
    </div>
  `;
  }

  if (!status || status.status === "unknown" || !status.latest) {
    return metaRow("meta.version", t("meta.versionUnknown", { local: localRaw }));
  }

  if (status.status === "up_to_date") {
    return metaRow(
      "meta.version",
      t("meta.versionUpToDate", { local: localRaw }),
    );
  }

  const latest = status.latest;
  const value = t("meta.versionLocalLatest", { local: localRaw, latest });
  const hintParts = [t("meta.versionUpdateHint")];
  if (status.recommended && status.recommended !== latest) {
    hintParts.push(t("meta.versionRecommend", { recommended: status.recommended }));
  }
  const hint = hintParts.join(" ");
  return `
    <div class="meta-row meta-row-version is-update">
      <span class="meta-label">${t("meta.version")}</span>
      <div class="meta-version-block">
        <p class="meta-value" title="${escapeHtml(value)}">${escapeHtml(value)}</p>
        <p class="meta-version-hint">${escapeHtml(hint)}</p>
      </div>
    </div>
  `;
}

export function renderApiKeyRow(settings: HermesSettings): string {
  if (!settings.api_key_env) {
    return metaRow("meta.apiKey", t("meta.apiKeyOptional"));
  }
  if (settings.api_key_configured && settings.api_key_hint) {
    return metaRow(
      "meta.apiKey",
      t("meta.apiKeySet", { hint: settings.api_key_hint }),
    );
  }
  return metaRow(
    "meta.apiKey",
    t("meta.apiKeyMissing"),
    settings.api_key_env || undefined,
  );
}

export function genericRuntimeAdvancedMeta(runtime: RuntimeDoctorResult): string {
  return [
    runtime.profile.key_source ? metaRow("meta.secrets", runtime.profile.key_source) : "",
    runtime.binary_path
      ? metaRow("meta.binary", t("meta.binaryFound"), runtime.binary_path)
      : "",
    runtime.config_paths.length
      ? metaRow(
          "meta.config",
          t("meta.configCount", { count: String(runtime.config_paths.length) }),
          runtime.config_paths.join(" · "),
        )
      : "",
  ]
    .filter(Boolean)
    .join("");
}

export function hermesAdvancedMeta(
  runtime: RuntimeDoctorResult,
  hermesModel: HermesSettings | null,
): string {
  const model = hermesModel;
  const keyNeedsAttention = Boolean(
    model?.api_key_env && !model.api_key_configured,
  );
  return [
    model?.provider ? metaRow("meta.provider", model.provider) : "",
    model?.base_url ? serviceRow(model.base_url) : "",
    model && !keyNeedsAttention ? renderApiKeyRow(model) : "",
    genericRuntimeAdvancedMeta(runtime),
  ]
    .filter(Boolean)
    .join("");
}

export function runtimeAdvancedMeta(
  runtime: RuntimeDoctorResult,
  hermesModel: HermesSettings | null,
): string {
  return runtime.id === "hermes"
    ? hermesAdvancedMeta(runtime, hermesModel)
    : genericRuntimeAdvancedMeta(runtime);
}

export type RuntimeCardActionContext = {
  preview?: RepairPreviewResponse;
  confirmPending: boolean;
  diagnoseOpenForRuntime: boolean;
  dismissed: boolean;
  hasActiveWorkspace: boolean;
  isAskRuntime: boolean;
  supportsBrowserMcp: boolean;
};

export function canOpenSession(runtimeId: string): boolean {
  return isAskRuntimeId(runtimeId);
}

function canUninstallRuntime(runtime: RuntimeDoctorResult): boolean {
  if (runtime.id !== "cursor") return true;
  const path = (runtime.binary_path ?? "").replace(/\\/g, "/");
  if (!path) return false;
  // A settings folder alone is not the program. The saved files stay after uninstall.
  return !path.endsWith("/.cursor");
}

export function runtimeHasProblems(preview?: RepairPreviewResponse): boolean {
  if (!preview) {
    return false;
  }
  return preview.summary.fail > 0 || preview.summary.warn > 0;
}

const ACTION_ICON = {
  diagnose:
    '<svg class="btn-action-icon" width="14" height="14" viewBox="0 0 24 24" fill="none" aria-hidden="true"><circle cx="11" cy="11" r="7" stroke="currentColor" stroke-width="2"/><path d="M20 20l-3.5-3.5" stroke="currentColor" stroke-width="2" stroke-linecap="round"/><path d="M8 11h6M11 8v6" stroke="currentColor" stroke-width="2" stroke-linecap="round"/></svg>',
  ask:
    '<svg class="btn-action-icon" width="14" height="14" viewBox="0 0 24 24" fill="none" aria-hidden="true"><rect x="3" y="4" width="18" height="12" rx="2" stroke="currentColor" stroke-width="2"/><path d="M8 20h8M12 16v4" stroke="currentColor" stroke-width="2" stroke-linecap="round"/><path d="M7 8h4M7 11h6" stroke="currentColor" stroke-width="2" stroke-linecap="round"/></svg>',
  uninstall:
    '<svg class="btn-action-icon" width="14" height="14" viewBox="0 0 24 24" fill="none" aria-hidden="true"><path d="M4 7h16M9 7V5a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1v2M6 7l1 12a2 2 0 0 0 2 2h6a2 2 0 0 0 2-2l1-12" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>',
  skills:
    '<svg class="btn-action-icon" width="14" height="14" viewBox="0 0 24 24" fill="none" aria-hidden="true"><path d="M12 3l2.2 5.2L19 10l-4.8 1.8L12 17l-2.2-5.2L5 10l4.8-1.8L12 3z" stroke="currentColor" stroke-width="2" stroke-linejoin="round"/><path d="M18.5 15.5l.9 2.1 2.1.9-2.1.9-.9 2.1-.9-2.1-2.1-.9 2.1-.9.9-2.1z" fill="currentColor" stroke="none"/></svg>',
  desktop:
    '<svg class="btn-action-icon" width="14" height="14" viewBox="0 0 24 24" fill="none" aria-hidden="true"><rect x="3" y="4" width="18" height="14" rx="2" stroke="currentColor" stroke-width="2"/><path d="M8 21h8" stroke="currentColor" stroke-width="2" stroke-linecap="round"/></svg>',
} as const;

function actionButton(
  kind: "primary" | "secondary",
  action: string,
  icon: string,
  label: string,
  opts?: { title?: string; extraAttrs?: string },
): string {
  const title = opts?.title ? ` title="${escapeHtml(opts.title)}"` : "";
  const extra = opts?.extraAttrs ? ` ${opts.extraAttrs}` : "";
  return `<button type="button" class="btn-${kind} btn-with-icon" data-action="${action}"${title}${extra}>${icon}<span>${escapeHtml(label)}</span></button>`;
}

export function renderStandardRuntimeActions(runtimeId: string): string {
  const dual = installsDesktopAndCli(runtimeId);
  const actions = [
    actionButton("primary", "diagnose-runtime", ACTION_ICON.diagnose, t("runtime.diagnose"), {
      title: t("runtime.diagnoseHint"),
    }),
    actionButton("secondary", "ask-session", ACTION_ICON.ask, t("runtime.ask"), {
      title: t("runtime.askHint"),
    }),
  ];
  if (dual) {
    actions.push(
      actionButton("secondary", "open-desktop-app", ACTION_ICON.desktop, t("runtime.openDesktop"), {
        title: t("runtime.openDesktopHint"),
      }),
    );
  } else {
    // Dual already has Open on the main row — Skills goes under More so EN still fits.
    actions.push(
      actionButton("secondary", "open-resources-skills", ACTION_ICON.skills, t("runtime.addSkills"), {
        title: t("runtime.addSkillsHint"),
      }),
    );
  }
  actions.push(
    actionButton("secondary", "uninstall-runtime", ACTION_ICON.uninstall, t("runtime.uninstall"), {
      title: t("runtime.uninstallHint"),
    }),
  );
  return actions.join("");
}

export function renderRuntimeCardActions(
  runtime: RuntimeDoctorResult,
  advancedContent = "",
  ctx: RuntimeCardActionContext,
): string {
  if (!runtime.installed) {
    return `<button type="button" class="btn-primary" data-action="install-runtime">${t("runtime.install")}</button>`;
  }

  const updateButton =
    appState.runtimeVersions.get(runtime.id)?.status === "below_minimum"
      ? `<button type="button" class="btn-primary" data-action="update-runtime">${escapeHtml(t("runtime.update"))}</button>`
      : "";

  if (!ctx.isAskRuntime) {
    if (canOpenSession(runtime.id)) {
      return `${updateButton}<button type="button" class="btn-primary" data-action="open-session">${t("runtime.open")}</button>`;
    }
    const actions = [
      actionButton("primary", "diagnose-runtime", ACTION_ICON.diagnose, t("runtime.diagnose"), {
        title: t("runtime.diagnoseHint"),
      }),
    ];
    if (canUninstallRuntime(runtime)) {
      actions.push(
        actionButton("secondary", "uninstall-runtime", ACTION_ICON.uninstall, t("runtime.uninstall"), {
          title: t("runtime.uninstallHint"),
        }),
      );
    }
    return `${updateButton}${actions.join("")}`;
  }

  const parts: string[] = [];
  if (updateButton) {
    parts.push(updateButton);
  }
  parts.push(renderStandardRuntimeActions(runtime.id));
  const canRepair = Boolean(ctx.preview?.can_apply_repair);
  const detailOpenForThis = ctx.diagnoseOpenForRuntime;

  if (!ctx.hasActiveWorkspace) {
    const hasProjects = Boolean(
      appState.lastWorkspaces && Object.keys(appState.lastWorkspaces.workspaces).length > 0,
    );
    const label = hasProjects ? t("runtime.activateWorkspace") : t("workspaces.register");
    parts.push(
      `<button type="button" class="btn-secondary" data-action="activate-workspace">${label}</button>`,
    );
  }
  if (canRepair && !detailOpenForThis) {
    parts.push(
      `<button type="button" class="btn-secondary" data-action="apply-repair">${t("repair.oneClick")}</button>`,
    );
  }

  const dual = installsDesktopAndCli(runtime.id);
  const skillsAdvanced = dual
    ? `<button type="button" class="btn-ghost" data-action="open-resources-skills" title="${escapeHtml(t("runtime.addSkillsHint"))}">${escapeHtml(t("runtime.addSkills"))}</button>`
    : "";
  parts.push(`
    <details class="runtime-advanced">
      <summary>${escapeHtml(t("runtime.advanced"))}</summary>
      ${advancedContent ? `<div class="runtime-advanced-meta">${advancedContent}</div>` : ""}
      <div class="runtime-advanced-actions">
        ${
          dual
            ? ""
            : `<button type="button" class="btn-ghost" data-action="open-session" data-open-terminal="1" title="${escapeHtml(t("runtime.openTerminalHint"))}">${escapeHtml(t("runtime.openTerminal"))}</button>`
        }
        ${skillsAdvanced}
        <button type="button" class="btn-ghost" data-action="wire-runtime" title="${escapeHtml(t("runtime.wireRuntimeHint"))}">${t("runtime.wireRuntime")}</button>
        <button type="button" class="btn-ghost" data-action="force-reinstall-runtime" title="${escapeHtml(t("runtime.forceReinstallHint"))}">${t("runtime.forceReinstall")}</button>
      </div>
    </details>
  `);

  return parts.join("");
}

function agentHomeBlurb(runtimeId: string): string {
  return tRuntimeBlurb(runtimeId);
}

/** Full duty line on the detail card. The tile only has room for the start of it. */
function dutyHtml(runtimeId: string): string {
  const duty = tRuntimeBlurb(runtimeId);
  return duty ? `<p class="footnote">${escapeHtml(duty)}</p>` : "";
}

function renderSoloHero(runtime: RuntimeDoctorResult): string {
  const blurb = agentHomeBlurb(runtime.id);
  return `
    <div class="runtime-solo-hero">
      <span class="runtime-solo-logo" aria-hidden="true">${agentBrandIconHtml(runtime.id)}</span>
      <div class="runtime-solo-copy">
        <p class="runtime-solo-kicker">${escapeHtml(t("runtimes.soloKicker"))}</p>
        <h2 class="runtime-tab-title">${escapeHtml(runtimeListName(runtime))}</h2>
        ${blurb ? `<p class="runtime-solo-blurb">${escapeHtml(blurb)}</p>` : ""}
      </div>
    </div>
  `;
}

export function renderHermesCard(
  runtime: RuntimeDoctorResult,
  hermesModel: HermesSettings | null,
  actionsHtml: string,
  relatedResourcesHtml: string,
  hero = false,
): string {
  const model = hermesModel ?? {
    provider: "",
    model: "",
    base_url: runtime.profile.gateway_url ?? "",
    api_key_env: null,
    api_key_configured: false,
    api_key_hint: null,
  };

  const keyNeedsAttention = Boolean(model.api_key_env && !model.api_key_configured);
  const providerLabel =
    model.provider === "custom"
      ? model.base_url.toLowerCase().includes("deepseek")
        ? `DeepSeek · ${t("meta.openaiCompatible")}`
        : t("meta.openaiCompatible")
      : model.provider;
  const modelSummary = [providerLabel, model.model].filter(Boolean).join(" · ");
  const versionStatus = appState.runtimeVersions.get(runtime.id);
  const tooOld = versionStatus?.status === "below_minimum";
  const summaryMeta = [
    renderVersionCompareRow(runtime, versionStatus),
    modelSummary ? metaRow("meta.model", modelSummary) : "",
    keyNeedsAttention ? renderApiKeyRow(model) : "",
  ]
    .filter(Boolean)
    .join("");
  const badgeClass = tooOld || keyNeedsAttention ? "warn" : "ok";
  const badgeText = tooOld
    ? t("runtime.needsUpdate")
    : keyNeedsAttention
      ? t("runtime.configAttention")
      : t("runtime.installed");

  return `
    <article class="runtime hermes${hero ? " has-hero" : ""}" data-runtime="hermes">
      ${renderSoloHero(runtime)}
      <div class="section-label runtime-card-label">
        <h2 class="runtime-tab-title">${escapeHtml(runtime.display_name)}</h2>
        <span class="badge ${badgeClass}">${badgeText}</span>
      </div>
      ${hero ? "" : dutyHtml(runtime.id)}
      ${summaryMeta ? `<div class="meta-grid">${summaryMeta}</div>` : ""}
      ${actionsHtml ? `<div class="card-actions">${actionsHtml}</div>` : ""}
      ${relatedResourcesHtml}
      <div class="card-hint repair-hint" data-repair-hint hidden></div>
    </article>
  `;
}

export function renderRuntimeCard(
  runtime: RuntimeDoctorResult,
  hermesModel: HermesSettings | null,
  actionsHtml: string,
  relatedResourcesHtml: string,
  hero = false,
): string {
  if (runtime.id === "hermes" && runtime.installed) {
    return renderHermesCard(runtime, hermesModel, actionsHtml, relatedResourcesHtml, hero);
  }

  const versionStatus = appState.runtimeVersions.get(runtime.id);
  const state = !runtime.installed
    ? t("runtime.notInstalled")
    : versionStatus?.status === "below_minimum"
      ? t("runtime.needsUpdate")
      : t("runtime.installed");
  const badgeClass = !runtime.installed
    ? "muted"
    : versionStatus?.status === "below_minimum"
      ? "warn"
      : "ok";
  const versionRow = renderVersionCompareRow(runtime, versionStatus);
  const subscription = subscriptionServiceRow(runtime.id);
  const summaryMeta = runtime.installed
    ? [
        versionRow,
        subscription || (runtime.profile.gateway_url ? serviceRow(runtime.profile.gateway_url) : ""),
      ]
        .filter(Boolean)
        .join("")
    : metaRow("meta.status", t("runtime.notDetected"));
  const previewBadge = isExperimentalRuntime(runtime.id)
    ? `<span class="badge warn">${escapeHtml(t("runtime.developerPreview"))}</span>`
    : "";

  return `
    <article class="runtime ${runtimeClass(runtime.id)}${hero ? " has-hero" : ""}" data-runtime="${runtime.id}">
      ${renderSoloHero(runtime)}
      <div class="section-label runtime-card-label">
        <h2 class="runtime-tab-title">${escapeHtml(runtime.display_name)}</h2>
        <span class="runtime-badges">
          ${previewBadge}
          <span class="badge ${badgeClass}">${state}</span>
        </span>
      </div>
      ${hero ? "" : dutyHtml(runtime.id)}
      ${summaryMeta ? `<div class="meta-grid">${summaryMeta}</div>` : ""}
      ${actionsHtml ? `<div class="card-actions">${actionsHtml}</div>` : ""}
      ${relatedResourcesHtml}
      <div class="card-hint repair-hint" data-repair-hint hidden></div>
      ${
        !runtime.installed
          ? `<p class="footnote runtime-install-footnote">${escapeHtml(t("runtime.installHint"))}</p>`
          : ""
      }
    </article>
  `;
}

export function resolveActiveRuntimeId(
  runtimes: RuntimeDoctorResult[],
  activeRuntimeId: string | null,
): string | null {
  if (runtimes.length === 0) {
    return null;
  }
  if (activeRuntimeId && runtimes.some((runtime) => runtime.id === activeRuntimeId)) {
    return activeRuntimeId;
  }
  return runtimes.find((runtime) => runtime.installed)?.id ?? runtimes[0].id;
}

export function runtimeTabDotClass(
  runtime: RuntimeDoctorResult,
  preview?: RepairPreviewResponse,
): string {
  if (!runtime.installed) {
    return "off";
  }
  if (runtime.incomplete_install || runtimeHasProblems(preview)) {
    return "warn";
  }
  return "ok";
}

export type RepairPreviewLookup =
  | Map<string, RepairPreviewResponse>
  | ((id: string) => RepairPreviewResponse | undefined);

function lookupPreview(
  previews: RepairPreviewLookup,
  runtimeId: string,
): RepairPreviewResponse | undefined {
  return typeof previews === "function" ? previews(runtimeId) : previews.get(runtimeId);
}

export function runtimeListName(runtime: { id: string; display_name: string }): string {
  if (runtime.id === "claude-code") return "Claude";
  if (runtime.id === "codex") return "Codex";
  return runtime.display_name.replace(/\s+(Code|CLI)$/i, "");
}

export function renderRuntimeTabs(
  runtimes: RuntimeDoctorResult[],
  selectedId: string,
  previews: RepairPreviewLookup,
): string {
  return runtimes
    .map((runtime) => {
      const active = runtime.id === selectedId;
      const preview = lookupPreview(previews, runtime.id);
      const shortName = runtimeListName(runtime);
      const duty = tRuntimeBlurb(runtime.id);
      const tileLine = tRuntimeTile(runtime.id);
      const versionStatus = appState.runtimeVersions.get(runtime.id);
      const stateLabel = !runtime.installed
        ? t("runtime.notInstalled")
        : versionStatus?.status === "below_minimum"
          ? t("runtime.needsUpdate")
          : runtime.incomplete_install || runtimeHasProblems(preview)
            ? t("runtime.configAttention")
            : t("runtime.installed");
      const versionMeta = versionStatus?.installed || runtime.version;
      const tabMeta = [stateLabel, versionMeta].filter(Boolean).join(" · ");
      const displayMeta = tileLine
        ? tileLine
        : isExperimentalRuntime(runtime.id)
          ? [t("runtime.experimentalShort"), tabMeta].filter(Boolean).join(" · ")
          : tabMeta;
      const tip = duty ? `${duty}（${stateLabel}）` : displayMeta;
      return `
        <button
          type="button"
          class="runtime-tab ${runtimeClass(runtime.id)} ${active ? "is-active" : ""}"
          role="tab"
          aria-selected="${active}"
          data-runtime-tab="${runtime.id}"
          title="${escapeHtml(tip)}"
        >
          <span class="runtime-tab-dot ${runtimeTabDotClass(runtime, preview)}" aria-hidden="true"></span>
          <span class="runtime-tab-logo" aria-hidden="true">${agentBrandIconHtml(runtime.id)}</span>
          <span class="runtime-tab-label">${escapeHtml(shortName)}</span>
          <span class="runtime-tab-meta">${escapeHtml(displayMeta)}</span>
        </button>
      `;
    })
    .join("");
}
