
import { listen } from "@tauri-apps/api/event";
import { setAgentBrandIcon } from "../agent-brand";
import { isTeamEdition } from "../edition";
import { appState, applyNativeAccounts } from "../app-state";
import { escapeHtml } from "../format";
import { cliReadyToUse, desktopNeedsAnotherLogin, formatProviderFailure, missingProviderFieldsMessage, teamupsLoginFailure, withProviderFailure, type ProviderField } from "../friendly-error";
import { getLocale, t } from "../i18n";
import { mergeLiveModels } from "../provider-models";
import { setProviderBrandIcon } from "../provider-brand";
import { PROVIDER_PRESETS } from "../provider-presets";
import { DEFAULT_TEAMUPS_BASE_URL, setTeamupsBaseUrl } from "../teamups-site";
import type {
  PersonalProviderListItem,
  PersonalProvidersDocument,
  PersonalProviderStatus,
  NativeAccountSwitch,
  ProviderProtocol,
  TeamupsAccountStatus,
  VideoConfigDocument,
} from "../types";
import type { PresetsApi } from "./presets";
import {
  activatePersonalProvider,
  deletePersonalProvider,
  getPersonalProviderStatus,
  listPersonalProviders,
  nativeAccountStatus,
  openBrowserUrl,
  resignNativeSubscription,
  signOutNativeSubscription,
  signOutTeamups,
  startTeamupsLogin,
  teamupsAccountStatus,
  getVideoConfig,
  selectVideoProvider,
  setVideoModel,
  upsertPersonalProvider as upsertPersonalProviderCommand,
  useCurrentService,
  useNativeSubscription,
  verifyPersonalProvider as verifyPersonalProviderCommand,
  verifyVideoKey,
} from "../ipc";
import {
  isCodingPlanUrl,
  paintVideoKeyForm,
  videoProviderDraft,
  videoProviderMatches,
} from "../video-key";
import {
  formatOfficialTokens,
  OFFICIAL_PROVIDER_ID,
  officialLineUsable,
  officialQuotaLines,
  officialQuotaState,
} from "../official-quota";

const personalSectionEl = document.querySelector<HTMLElement>("#personal-section")!;
const personalListViewEl = document.querySelector<HTMLElement>("#personal-list-view")!;
const personalFormViewEl = document.querySelector<HTMLElement>("#personal-form-view")!;
const videoFormViewEl = document.querySelector<HTMLElement>("#video-form-view")!;
const videoFormEl = document.querySelector<HTMLFormElement>("#video-form")!;
const videoKeyEl = document.querySelector<HTMLInputElement>("#video-form-key")!;
const videoUrlEl = document.querySelector<HTMLInputElement>("#video-form-url")!;
const videoAdvancedEl = document.querySelector<HTMLDetailsElement>("#video-form-advanced");
const videoHintEl = document.querySelector<HTMLElement>("#video-form-hint")!;
const videoSaveEl = document.querySelector<HTMLButtonElement>("#video-form-save")!;
const videoVerifyEl = document.querySelector<HTMLButtonElement>("#video-form-verify")!;
const videoBackEl = document.querySelector<HTMLButtonElement>("#video-form-back")!;
const personalUsageViewEl = document.querySelector<HTMLElement>("#personal-usage-view");
const personalStatusEl = document.querySelector<HTMLElement>("#personal-status")!;
const personalConnectedEl = document.querySelector<HTMLElement>("#personal-connected")!;
const personalConnectedUrlEl = document.querySelector<HTMLElement>("#personal-connected-url");
const personalConnectedMetaEl = document.querySelector<HTMLElement>("#personal-connected-meta");
const personalListEl = document.querySelector<HTMLUListElement>("#personal-list")!;
const personalListHintEl = document.querySelector<HTMLElement>("#personal-list-hint")!;
const nativeFoldEl = document.querySelector<HTMLDetailsElement>("#native-accounts")!;
const nativeFoldLabelEl = document.querySelector<HTMLElement>("#native-accounts-label")!;
const nativeAccountListEl = document.querySelector<HTMLUListElement>("#native-account-list")!;
const personalFormEl = document.querySelector<HTMLFormElement>("#personal-form")!;
const personalFormTitleEl = document.querySelector<HTMLElement>("#personal-form-title")!;
const personalIdEl = document.querySelector<HTMLInputElement>("#personal-id")!;
const personalNameEl = document.querySelector<HTMLInputElement>("#personal-name")!;
const personalUrlEl = document.querySelector<HTMLInputElement>("#personal-url")!;
const personalKeyEl = document.querySelector<HTMLInputElement>("#personal-key")!;
const personalModelEl = document.querySelector<HTMLInputElement>("#personal-model")!;
const personalModelSelectEl = document.querySelector<HTMLSelectElement>("#personal-model-select");
const personalProtocolEl = document.querySelector<HTMLSelectElement>("#personal-protocol")!;
const personalPresetEl = document.querySelector<HTMLSelectElement>("#personal-preset")!;
const personalAddEl = document.querySelector<HTMLButtonElement>("#personal-add")!;
const personalBackEl = document.querySelector<HTMLButtonElement>("#personal-back")!;
const personalVerifyEl = document.querySelector<HTMLButtonElement>("#personal-verify")!;
const personalSaveEl = document.querySelector<HTMLButtonElement>("#personal-save")!;
const personalApplyEl = document.querySelector<HTMLButtonElement>("#personal-apply")!;
const personalHintEl = document.querySelector<HTMLElement>("#personal-hint")!;

let officialAccount: TeamupsAccountStatus | null = null;
let officialLoginWaiting = false;
let officialBalanceTimer: ReturnType<typeof setTimeout> | null = null;
let officialBalanceWatch: { until: number; leftApp: boolean; baseline: string } | null = null;

function stopOfficialLoginPoll(): void {
  officialLoginWaiting = false;
}

/** Both editions show 官方, even before sign-in creates the saved row.
 * `local-cluster` lives on the team-only 本地部署 tab (`#cluster-card`). */
function providersForDisplay(doc: PersonalProvidersDocument): PersonalProviderListItem[] {
  const withoutCluster = doc.providers.filter((item) => item.id !== "local-cluster");
  if (withoutCluster.some((item) => item.id === OFFICIAL_PROVIDER_ID)) {
    return withoutCluster;
  }
  const placeholder: PersonalProviderListItem = {
    id: OFFICIAL_PROVIDER_ID,
    name: t("personal.officialName"),
    url: officialAccount?.base_url || DEFAULT_TEAMUPS_BASE_URL,
    model: "",
    protocol: "openai",
    api_key_hint: "",
    active: false,
  };
  return [placeholder, ...withoutCluster];
}

const AVATAR_TONES = 6;

function avatarTone(key: string): number {
  let hash = 0;
  for (const ch of key) hash = (hash * 31 + ch.charCodeAt(0)) >>> 0;
  return hash % AVATAR_TONES;
}

/** Signed in and has trial calls or tokens left. Unknown until the account loads. */
function officialUsable(): boolean {
  if (!officialAccount) return true;
  return officialLineUsable(officialAccount);
}

/** One line, both pools — the same wording the Ask model chip renders. */
function officialDescription(): string {
  return officialQuotaLines(officialQuotaState(officialAccount)).join(" · ");
}

export type PersonalDeps = {
  presets: PresetsApi;
  refresh: () => Promise<void>;
  loadModeStatus: () => Promise<void>;
  /** This saved service's own tokens, or null when it has none this month. */
  usageFor?: (id: string, name: string) => { today: number; month: number } | null;
};

export type PersonalApi = ReturnType<typeof createPersonalController>;

export function createPersonalController(deps: PersonalDeps) {
  const { presets } = deps;

  function renderPersonalProviderStatus(status: PersonalProviderStatus) {
    personalSectionEl.classList.toggle("is-configured", status.configured);
    // Status is shown on the active list row — keep this block hidden.
    personalConnectedEl.hidden = true;
    personalStatusEl.textContent = status.configured
      ? t("personal.configured")
      : t("personal.notConfigured");
    if (personalConnectedUrlEl) personalConnectedUrlEl.textContent = "";
    if (personalConnectedMetaEl) personalConnectedMetaEl.textContent = "";
  }

  function renderPersonalProviderList(doc: PersonalProvidersDocument) {
    const videoBody = document.querySelector<HTMLElement>("#video-key-body");
    if (videoBody) {
      void paintVideoKeyForm(videoBody, {
        onSaved: () => void loadPersonalProviderList(),
        onEdit: (vendor, providerId) => openVideoProviderForm(vendor, providerId),
      });
    }
    personalListEl.innerHTML = "";
    const providers = providersForDisplay(doc);
    const officialSaved = doc.providers.some((item) => item.id === OFFICIAL_PROVIDER_ID);
    if (providers.length === 0) {
      const empty = document.createElement("li");
      empty.className = "provider-item provider-item-empty";
      empty.innerHTML = `
      <div class="provider-item-main">
        <p class="provider-item-kicker">${escapeHtml(t("personal.preset"))}</p>
        <p class="provider-item-title">${escapeHtml(t("personal.emptyTitle"))}</p>
        <p class="provider-item-desc">${escapeHtml(t("personal.emptyList"))}</p>
      </div>
    `;
      personalListEl.appendChild(empty);
      return;
    }

    const personalModeActive = appState.lastModeStatus?.mode !== "team";
    for (const item of providers) {
      const officialProvider = item.id === OFFICIAL_PROVIDER_ID;
      const officialSignedIn = officialProvider && officialAccount?.signed_in === true;
      const officialNeedsLogin =
        officialProvider && (!officialSaved || officialAccount?.signed_in === false);
      const officialName = officialAccount?.name?.trim() || "";
      const routingActive = item.active && personalModeActive;
      const presetId = presets.matchPresetId(item.name, item.url, item.protocol);
      const brand =
        officialProvider
          ? t("personal.officialName")
          : presetId !== "custom"
          ? PROVIDER_PRESETS[presetId]?.chip ?? PROVIDER_PRESETS[presetId]?.name ?? item.name
          : item.name.trim() || t("personal.presetCustom");
      const titleText = officialProvider ? t("personal.officialName") : item.name.trim() || brand;

      // A click on the card itself switches to it, or signs in for 官方.
      const cardAction = officialNeedsLogin
        ? "official-login"
        : item.active
          ? ""
          : "activate-provider";

      const li = document.createElement("li");
      li.className = `provider-item${routingActive ? " is-active" : ""}${
        cardAction ? " is-pickable" : ""
      }${switchingId === item.id ? " is-switching" : ""}`;
      li.dataset.providerId = item.id;
      if (cardAction) {
        li.dataset.action = cardAction;
        li.tabIndex = 0;
        li.setAttribute("role", "button");
        li.title =
          cardAction === "official-login"
            ? t("personal.cardLoginHint")
            : t("personal.cardSwitchHint", { name: titleText });
      }

      const main = document.createElement("div");
      main.className = "provider-item-main";

      const avatar = document.createElement("span");
      avatar.className = "provider-avatar";
      avatar.setAttribute("aria-hidden", "true");
      const brandKey = officialProvider ? "official" : presetId;
      if (!setProviderBrandIcon(avatar, brandKey)) {
        avatar.dataset.tone = String(avatarTone(brandKey || brand));
        avatar.textContent = Array.from(brand.trim() || "?")[0].toUpperCase();
      }

      const title = document.createElement("p");
      title.className = "provider-item-title";
      const titleName = document.createElement("span");
      titleName.className = "provider-item-name";
      titleName.textContent =
        officialSignedIn && officialName ? `${titleText} · ${officialName}` : titleText;
      title.appendChild(titleName);
      if (routingActive) {
        const badge = document.createElement("span");
        badge.className = "provider-badge";
        badge.textContent = t("personal.activeBadge");
        title.appendChild(badge);
      }

      // Second line: model, then what this service has used (or 官方's balance).
      const sub = document.createElement("p");
      sub.className = "provider-item-sub";
      if (item.model.trim()) {
        const model = document.createElement("span");
        model.className = "provider-item-meta";
        model.textContent = item.model;
        sub.appendChild(model);
      }
      const used = deps.usageFor?.(item.id, item.name) ?? null;
      const note =
        switchingId === item.id
          ? t("personal.switching")
          : officialProvider
            ? officialNeedsLogin
              ? t("personal.officialNeedsLogin")
              : officialDescription()
            : used
              ? t("personal.itemUsage", {
                  today: formatOfficialTokens(used.today),
                  month: formatOfficialTokens(used.month),
                })
              : "";
      if (note) {
        const noteEl = document.createElement("span");
        noteEl.className = "provider-item-note";
        noteEl.textContent = note;
        noteEl.title = note;
        sub.appendChild(noteEl);
      }
      if (!sub.childElementCount) sub.hidden = true;

      main.append(title, sub);

      const actions = document.createElement("div");
      actions.className = "provider-item-actions";

      if (officialNeedsLogin) {
        const loginBtn = document.createElement("button");
        loginBtn.type = "button";
        loginBtn.className = "btn-primary btn-compact";
        loginBtn.dataset.action = "official-login";
        loginBtn.dataset.providerId = item.id;
        loginBtn.textContent = t("personal.officialLogin");
        actions.appendChild(loginBtn);
      } else if (officialProvider && !officialUsable()) {
        // Out of balance: the way to fix it stays in sight, not in the menu.
        const membershipBtn = document.createElement("button");
        membershipBtn.type = "button";
        membershipBtn.className = "btn-secondary btn-compact";
        membershipBtn.dataset.action = "official-membership";
        membershipBtn.dataset.providerId = item.id;
        membershipBtn.textContent = t("personal.officialOpen");
        actions.appendChild(membershipBtn);
      } else {
        const pick = document.createElement("span");
        pick.className = "provider-pick";
        pick.setAttribute("aria-hidden", "true");
        actions.appendChild(pick);
      }

      const menuItems: Array<{ action: string; label: string; danger?: boolean }> =
        officialProvider
          ? [
              ...(officialSignedIn
                ? [{ action: "official-switch", label: t("personal.officialSwitch") }]
                : []),
              {
                action: "official-membership",
                label:
                  officialAccount?.official?.via === "member"
                    ? t("personal.officialManage")
                    : t("personal.officialOpen"),
              },
            ]
          : [
              { action: "edit-provider", label: t("personal.edit") },
              { action: "delete-provider", label: t("personal.delete"), danger: true },
            ];

      const menuBtn = document.createElement("button");
      menuBtn.type = "button";
      menuBtn.className = "provider-menu-btn";
      menuBtn.dataset.action = "open-menu";
      menuBtn.dataset.providerId = item.id;
      menuBtn.setAttribute("aria-haspopup", "menu");
      menuBtn.setAttribute("aria-label", t("personal.moreActions"));
      menuBtn.title = t("personal.moreActions");
      menuBtn.textContent = "⋯";

      const menu = document.createElement("div");
      menu.className = "provider-menu";
      menu.setAttribute("role", "menu");
      menu.hidden = true;
      for (const entry of menuItems) {
        const option = document.createElement("button");
        option.type = "button";
        option.setAttribute("role", "menuitem");
        option.className = `provider-menu-item${entry.danger ? " is-danger" : ""}`;
        option.dataset.action = entry.action;
        option.dataset.providerId = item.id;
        option.textContent = entry.label;
        menu.appendChild(option);
      }
      actions.append(menuBtn, menu);

      li.append(avatar, main, actions);
      personalListEl.appendChild(li);
    }
  }

  let nativeBusyId: string | null = null;

  function accountLabel(runtimeId: string): string {
    if (runtimeId === "codex") return t("native.chatgpt");
    if (runtimeId === "qoder") return t("native.qoder");
    if (runtimeId === "cursor") return t("native.cursor");
    if (runtimeId === "workbuddy") return t("native.workbuddy");
    if (runtimeId === "zcode") return t("native.zcode");
    if (runtimeId === "antigravity") return t("native.antigravity");
    return t("native.claude");
  }

  function toolLabel(runtimeId: string): string {
    if (runtimeId === "codex") return "Codex";
    if (runtimeId === "qoder") return "Qoder";
    if (runtimeId === "cursor") return "Cursor";
    if (runtimeId === "workbuddy") return "WorkBuddy";
    if (runtimeId === "zcode") return "ZCode";
    if (runtimeId === "antigravity") return "Antigravity";
    return "Claude Code";
  }

  function chipLabel(runtimeId: string): string {
    if (runtimeId === "codex") return t("native.chipChatgpt");
    if (runtimeId === "qoder") return t("native.chipQoder");
    if (runtimeId === "cursor") return t("native.chipCursor");
    if (runtimeId === "workbuddy") return t("native.chipWorkbuddy");
    if (runtimeId === "zcode") return t("native.chipZcode");
    if (runtimeId === "antigravity") return t("native.chipAntigravity");
    return t("native.chipClaude");
  }

  function loginButtonLabel(runtimeId: string): string {
    if (runtimeId === "codex") return t("native.loginChatgpt");
    if (runtimeId === "qoder") return t("native.loginQoder");
    if (runtimeId === "cursor") return t("native.loginCursor");
    if (runtimeId === "workbuddy") return t("native.loginWorkbuddy");
    if (runtimeId === "zcode") return t("native.loginZcode");
    if (runtimeId === "antigravity") return t("native.loginAntigravity");
    return t("native.loginClaude");
  }

  function applyOkText(name: string): string {
    const kept = appState.nativeAccounts
      .filter((row) => row.using_subscription)
      .map((row) => toolLabel(row.runtime_id));
    if (kept.length === 0) return t("personal.applyOk", { name });
    const sep = getLocale() === "en" ? ", " : "、";
    return t("personal.applyOkKept", { name, kept: kept.join(sep) });
  }

  function nativeOutcome(result: NativeAccountSwitch): string {
    const tool = toolLabel(result.runtime_id);
    const account = accountLabel(result.runtime_id);
    const name = result.provider_name.trim() || t("native.revertCurrent");
    switch (result.outcome) {
      case "using":
        return t("native.usingDone", { tool, account });
      case "reverted":
        return t("native.reverted", { tool, name, account });
      case "unreachable":
        return t("native.unreachable");
      case "missing_tool":
        if (result.runtime_id === "codex") return t("native.missingCodex");
        if (result.runtime_id === "qoder") return t("native.missingQoder");
        if (result.runtime_id === "cursor") return t("native.missingCursor");
        if (result.runtime_id === "workbuddy") return t("native.missingWorkbuddy");
        if (result.runtime_id === "zcode") return t("native.missingZcode");
        if (result.runtime_id === "antigravity") return t("native.missingAntigravity");
        return t("native.missingClaude");
      case "no_provider":
        return t("native.noProvider");
      case "unsupported":
        return t("native.unsupported", { tool });
      default: {
        const detail = result.detail?.trim();
        return detail
          ? t("native.incompleteDetail", { detail })
          : t("native.incomplete");
      }
    }
  }

  function renderNativeAccounts() {
    if (isTeamEdition()) {
      nativeFoldEl.hidden = true;
      nativeAccountListEl.replaceChildren();
      return;
    }
    const MANAGED_NATIVE_IDS = new Set([
      "codex",
      "claude-code",
      "qoder",
      "cursor",
      "workbuddy",
      "zcode",
      "antigravity",
    ]);
    const rows = appState.nativeAccounts.filter(
      (row) => row.visible && MANAGED_NATIVE_IDS.has(row.runtime_id),
    );
    nativeFoldEl.hidden = rows.length === 0;
    const using = rows
      .filter((row) => row.using_subscription || row.logged_in)
      .map((row) => toolLabel(row.runtime_id));
    const sep = getLocale() === "en" ? ", " : "、";
    nativeFoldLabelEl.textContent = using.length
      ? t("native.foldUsing", { tools: using.join(sep) })
      : t("native.group");
    nativeAccountListEl.replaceChildren();
    for (const row of rows) {
      const account = accountLabel(row.runtime_id);
      const busy = nativeBusyId === row.runtime_id;
      const provider = row.provider_name.trim();
      const li = document.createElement("li");
      li.className = `provider-item${row.using_subscription ? " is-active" : ""}`;
      const avatar = document.createElement("span");
      avatar.className = "provider-avatar is-brand";
      avatar.setAttribute("aria-hidden", "true");
      setAgentBrandIcon(avatar, row.runtime_id);
      const main = document.createElement("div");
      main.className = "provider-item-main";
      const title = document.createElement("p");
      title.className = "provider-item-title";
      const titleName = document.createElement("span");
      titleName.className = "provider-item-name";
      titleName.textContent = toolLabel(row.runtime_id);
      title.appendChild(titleName);
      const sub = document.createElement("p");
      sub.className = "provider-item-sub";
      const chip = document.createElement("span");
      chip.className = "provider-item-meta";
      chip.textContent = chipLabel(row.runtime_id);
      const note = document.createElement("span");
      note.className = "provider-item-note";
      const noteText = busy
        ? t("native.loggingIn")
        : desktopNeedsAnotherLogin(row)
          ? t("account.desktopAgain")
          : cliReadyToUse(row) || row.using_subscription
            ? t("account.ready")
            : t("native.onlyTool");
      note.textContent = noteText;
      note.title = busy ? t("native.loggingInHint") : noteText;
      sub.append(chip, note);
      main.append(title, sub);
      const actions = document.createElement("div");
      actions.className = "provider-item-actions";
      const button = document.createElement("button");
      button.type = "button";
      button.className = "btn-secondary btn-compact";
      button.disabled = busy;
      button.dataset.runtimeId = row.runtime_id;
      button.dataset.action = row.using_subscription ? "use-service" : "use-subscription";
      button.textContent = row.using_subscription
        ? provider
          ? t("native.revert", { name: provider })
          : t("native.revertCurrent")
        : row.logged_in && !row.desktop_needs_sync
          ? t("native.useLoggedAccount", { account })
          : row.desktop_logged_in
            ? t("chat.modelSyncDesktopCta", { account })
            : loginButtonLabel(row.runtime_id);
      actions.appendChild(button);
      if (row.logged_in) {
        const resyncBtn = document.createElement("button");
        resyncBtn.type = "button";
        resyncBtn.className = "btn-ghost btn-compact";
        resyncBtn.disabled = busy;
        resyncBtn.dataset.runtimeId = row.runtime_id;
        resyncBtn.dataset.action = "resync-subscription";
        resyncBtn.textContent = t("chat.modelAccountResync");
        actions.appendChild(resyncBtn);

        const signOutBtn = document.createElement("button");
        signOutBtn.type = "button";
        signOutBtn.className = "btn-ghost btn-compact";
        signOutBtn.disabled = busy;
        signOutBtn.dataset.runtimeId = row.runtime_id;
        signOutBtn.dataset.action = "signout-subscription";
        signOutBtn.textContent = t("chat.modelAccountSignOut");
        actions.appendChild(signOutBtn);
      }
      li.append(avatar, main, actions);
      nativeAccountListEl.appendChild(li);
    }
  }

  async function loadNativeAccounts(probe: boolean) {
    try {
      const status = await nativeAccountStatus(probe);
      applyNativeAccounts(status.rows, probe);
      renderNativeAccounts();
    } catch {
      nativeFoldEl.hidden = true;
    }
  }

  async function onNativeAccountAction(
    runtimeId: string,
    action: "use-subscription" | "use-service" | "resync-subscription" | "signout-subscription",
  ) {
    if (nativeBusyId) return;
    nativeBusyId = runtimeId;
    renderNativeAccounts();
    personalListHintEl.hidden = false;
    personalListHintEl.textContent =
      action === "use-subscription" || action === "resync-subscription"
        ? t("native.loggingInHint")
        : t("personal.applying");
    try {
      const result =
        action === "use-subscription"
          ? await useNativeSubscription(runtimeId)
          : action === "resync-subscription"
            ? await resignNativeSubscription(runtimeId)
            : action === "signout-subscription"
              ? await signOutNativeSubscription(runtimeId)
              : await useCurrentService(runtimeId);
      await loadNativeAccounts(false);
      personalListHintEl.textContent =
        result.outcome === "signed_out"
          ? t("chat.modelAccountSignedOut", { account: accountLabel(runtimeId) })
          : nativeOutcome(result);
      settleAfterProviderSwitch();
    } catch (error) {
      personalListHintEl.textContent = withProviderFailure("personal.applyFailed", error);
    } finally {
      nativeBusyId = null;
      renderNativeAccounts();
    }
  }

  let switchInFlight = false;
  let switchingId: string | null = null;

  function closeProviderMenus(except?: HTMLElement | null): void {
    personalListEl.querySelectorAll<HTMLElement>(".provider-menu").forEach((menu) => {
      if (menu === except) return;
      menu.hidden = true;
      menu.closest(".provider-item")?.classList.remove("is-menu-open");
      const del = menu.querySelector<HTMLButtonElement>('[data-action="confirm-delete"]');
      if (del) {
        del.dataset.action = "delete-provider";
        del.textContent = t("personal.delete");
      }
    });
  }

  async function loadPersonalProviderList() {
    const [status, doc] = await Promise.all([
      getPersonalProviderStatus(),
      listPersonalProviders(),
    ]);
    appState.personalProvidersDoc = doc;
    renderPersonalProviderStatus(status);
    renderPersonalProviderList(doc);
    void loadNativeAccounts(true);
  }

  function officialBalanceKey(): string {
    const official = officialAccount?.official;
    if (!official) return "";
    return `${official.via}:${official.trial_calls_left}:${official.tokens_remaining}:${official.token_cap}`;
  }

  function stopOfficialBalanceWatch(): void {
    officialBalanceWatch = null;
    if (officialBalanceTimer != null) {
      clearTimeout(officialBalanceTimer);
      officialBalanceTimer = null;
    }
  }

  function noteOfficialBalanceRefresh(): void {
    const watch = officialBalanceWatch;
    if (!watch) return;
    const official = officialAccount?.official;
    const credited =
      official?.via === "member" ||
      (official?.tokens_remaining ?? 0) > 0 ||
      (official?.token_cap ?? 0) > 0;
    if (credited || officialBalanceKey() !== watch.baseline) {
      if (
        personalListHintEl.textContent === t("personal.officialBalancePending") ||
        personalListHintEl.textContent === t("personal.officialBalanceWatch")
      ) {
        personalListHintEl.hidden = true;
        personalListHintEl.textContent = "";
      }
      stopOfficialBalanceWatch();
      return;
    }
    if (Date.now() >= watch.until) {
      stopOfficialBalanceWatch();
    }
    if (watch.leftApp && officialAccount?.signed_in) {
      personalListHintEl.hidden = false;
      personalListHintEl.textContent = t("personal.officialBalancePending");
    }
  }

  function scheduleOfficialBalancePoll(): void {
    if (officialBalanceTimer != null) clearTimeout(officialBalanceTimer);
    const watch = officialBalanceWatch;
    if (!watch || Date.now() >= watch.until) {
      officialBalanceTimer = null;
      return;
    }
    officialBalanceTimer = setTimeout(() => {
      officialBalanceTimer = null;
      void refreshOfficialAccount();
    }, 4000);
  }

  function startOfficialBalanceWatch(): void {
    officialBalanceWatch = {
      until: Date.now() + 3 * 60 * 1000,
      leftApp: document.visibilityState === "hidden",
      baseline: officialBalanceKey(),
    };
    personalListHintEl.hidden = false;
    personalListHintEl.textContent = t("personal.officialBalanceWatch");
    scheduleOfficialBalancePoll();
  }

  let officialRefreshInFlight = false;

  async function refreshOfficialAccount() {
    if (officialRefreshInFlight) return;
    officialRefreshInFlight = true;
    try {
      const account = await teamupsAccountStatus().catch(() => null);
      if (!account) return;
      officialAccount = account;
      setTeamupsBaseUrl(account.base_url);
      const doc = appState.personalProvidersDoc;
      if (doc) renderPersonalProviderList(doc);
      noteOfficialBalanceRefresh();
      if (officialBalanceWatch) scheduleOfficialBalancePoll();
    } finally {
      officialRefreshInFlight = false;
    }
  }

  async function loadPersonalProviderStatus() {
    try {
      await loadPersonalProviderList();
      await refreshOfficialAccount();
    } catch (error) {
      personalStatusEl.textContent = withProviderFailure("personal.applyFailed", error);
    }
  }

  function finishOfficialLogin(status: string, message?: string): void {
    if (!officialLoginWaiting) return;
    officialLoginWaiting = false;
    personalListHintEl.hidden = false;
    if (status === "approved") {
      personalListHintEl.textContent = t("resources.mallLoginOk");
      void loadPersonalProviderStatus();
      return;
    }
    personalListHintEl.textContent =
      status === "expired" || status === "denied"
        ? t("resources.mallLoginExpired")
        : teamupsLoginFailure(message || "");
  }

  async function switchOfficialAccount(): Promise<void> {
    stopOfficialLoginPoll();
    stopOfficialBalanceWatch();
    personalListHintEl.hidden = false;
    personalListHintEl.textContent = t("personal.officialSwitching");
    try {
      officialAccount = await signOutTeamups();
      setTeamupsBaseUrl(officialAccount?.base_url);
      const doc = appState.personalProvidersDoc;
      if (doc) renderPersonalProviderList(doc);
      await startOfficialLogin();
    } catch (error) {
      personalListHintEl.hidden = false;
      personalListHintEl.textContent = teamupsLoginFailure(error);
    }
  }

  async function startOfficialLogin(): Promise<void> {
    officialLoginWaiting = true;
    personalListHintEl.hidden = false;
    personalListHintEl.textContent = t("resources.mallLoggingIn");
    try {
      const started = await startTeamupsLogin();
      await openBrowserUrl(started.verification_url);
    } catch (error) {
      officialLoginWaiting = false;
      personalListHintEl.hidden = false;
      personalListHintEl.textContent = teamupsLoginFailure(error);
    }
  }

  function openOfficialMembership(): void {
    const base = officialAccount?.base_url?.replace(/\/+$/, "") || DEFAULT_TEAMUPS_BASE_URL;
    startOfficialBalanceWatch();
    void openBrowserUrl(`${base}/membership`);
  }

  /** First-run hands off here once the provider page is showing. */
  async function beginOfficialPath(path: "login" | "buy"): Promise<void> {
    if (path === "login") {
      await startOfficialLogin();
      return;
    }
    // The balance watch diffs against the loaded account, so load it first.
    if (!officialAccount) await refreshOfficialAccount();
    openOfficialMembership();
  }

  function settleAfterProviderSwitch() {
    void refreshOfficialAccount().finally(() => {
      void deps.loadModeStatus();
      void deps.refresh();
    });
  }

  function showPersonalListView() {
    personalListViewEl.hidden = false;
    personalFormViewEl.hidden = true;
    videoFormViewEl.hidden = true;
    if (personalUsageViewEl) personalUsageViewEl.hidden = true;
  }

  function showPersonalFormView(mode: "add" | "edit") {
    personalListViewEl.hidden = true;
    personalFormViewEl.hidden = false;
    videoFormViewEl.hidden = true;
    if (personalUsageViewEl) personalUsageViewEl.hidden = true;
    personalFormTitleEl.textContent =
      mode === "edit" ? t("personal.formEdit") : t("personal.formAdd");
    setPersonalHint("hide");
  }

  function openAddProviderForm(): void {
    resetPersonalForm();
    showPersonalFormView("add");
  }

  function setPersonalHint(
    tone: "ok" | "error" | "busy" | "info" | "hide",
    message = "",
  ): void {
    personalHintEl.classList.remove("is-ok", "is-error", "is-busy", "is-info");
    if (tone === "hide" || !message) {
      personalHintEl.hidden = true;
      personalHintEl.textContent = "";
      return;
    }
    personalHintEl.hidden = false;
    personalHintEl.textContent = message;
    personalHintEl.classList.add(`is-${tone}`);
  }

  function resetPersonalForm() {
    personalIdEl.value = "";
    personalNameEl.value = "";
    personalUrlEl.value = "";
    personalKeyEl.value = "";
    personalModelEl.value = "";
    personalProtocolEl.value = "openai";
    personalKeyEl.placeholder = "sk-…";
    presets.applyProviderPreset("deepseek");
  }

  let videoDraftVendor: "happywan" | "seedance" = "happywan";
  let videoDraftId: string | null = null;
  let videoDraftModel: "happywan" | "happywan-prime" = "happywan";
  let videoFormDoc: VideoConfigDocument | null = null;

  function dedicatedVideoProvider(vendor: "happywan" | "seedance", providerId: string | null) {
    if (!providerId) return undefined;
    const item = appState.personalProvidersDoc?.providers.find((provider) => provider.id === providerId);
    if (!item || item.active || isCodingPlanUrl(item.url) || !videoProviderMatches(item.url, vendor, item.name)) {
      return undefined;
    }
    return item;
  }

  function paintVideoChoiceIcons() {
    videoFormViewEl.querySelectorAll<HTMLElement>("[data-video-icon]").forEach((el) => {
      if (el.dataset.brand) return;
      const preset = el.dataset.videoIcon ?? "";
      if (!setProviderBrandIcon(el, preset)) return;
      let html = el.innerHTML;
      for (const match of html.matchAll(/\bid="([^"]+)"/g)) {
        const id = match[1];
        const next = `${id}-form-${preset}`;
        html = html.split(`id="${id}"`).join(`id="${next}"`).split(`url(#${id})`).join(`url(#${next})`);
      }
      el.innerHTML = html;
    });
  }

  function markVideoVendor(vendor: "happywan" | "seedance") {
    videoFormViewEl.querySelectorAll<HTMLButtonElement>("[data-video-vendor]").forEach((button) => {
      const on = button.dataset.videoVendor === vendor;
      button.classList.toggle("is-active", on);
      button.setAttribute("aria-selected", on ? "true" : "false");
    });
    videoFormViewEl.querySelectorAll<HTMLElement>("[data-video-note]").forEach((note) => {
      const id = note.dataset.videoNote ?? "";
      const source = id === "seedance" ? t("resources.videoSeedanceSource") : t("resources.videoHappyWanSource");
      const choice = videoFormDoc?.choices.find((item) => item.vendor === id);
      note.textContent = choice?.api_key_hint ? `${source} · ${choice.api_key_hint}` : source;
    });
    const speed = document.getElementById("video-form-speed");
    if (speed) speed.hidden = vendor !== "happywan";
    videoFormViewEl.querySelectorAll<HTMLButtonElement>("[data-video-speed]").forEach((button) => {
      const on = button.dataset.videoSpeed === videoDraftModel;
      button.classList.toggle("is-on", on);
      button.setAttribute("aria-pressed", on ? "true" : "false");
    });
    const existing = dedicatedVideoProvider(vendor, videoDraftId);
    const draft = videoProviderDraft(vendor);
    videoUrlEl.placeholder = draft.url;
    if (!videoUrlEl.value.trim()) videoUrlEl.value = existing?.url || draft.url;
    videoKeyEl.placeholder = existing
      ? t("personal.keyKeepHint")
      : vendor === "seedance"
        ? t("resources.videoPasteSeedance")
        : t("resources.videoPasteHappyWan");
    const status = document.getElementById("video-form-status");
    if (status) {
      const hint = existing?.api_key_hint ?? "";
      status.hidden = hint.length === 0;
      status.textContent = hint ? t("resources.videoSavedLine", { hint }) : "";
    }
  }

  function rememberVideoVendor(vendor: "happywan" | "seedance") {
    videoDraftVendor = vendor;
    const choice = videoFormDoc?.choices.find((item) => item.vendor === vendor);
    const existing = dedicatedVideoProvider(vendor, choice?.provider_id ?? null);
    videoDraftId = existing?.id ?? null;
    videoKeyEl.value = "";
    videoUrlEl.value = existing?.url || videoProviderDraft(vendor).url;
    markVideoVendor(vendor);
  }

  async function loadVideoFormDoc() {
    try {
      videoFormDoc = await getVideoConfig();
      videoDraftModel = videoFormDoc.model === "happywan-prime" ? "happywan-prime" : "happywan";
      const choice = videoFormDoc.choices.find((item) => item.vendor === videoDraftVendor);
      const existing = dedicatedVideoProvider(videoDraftVendor, choice?.provider_id ?? videoDraftId);
      if (existing) videoDraftId = existing.id;
    } catch {
      videoFormDoc = null;
    }
    markVideoVendor(videoDraftVendor);
  }

  function setVideoHint(tone: "ok" | "error" | "busy" | "hide", message = "") {
    videoHintEl.classList.remove("is-ok", "is-error", "is-busy", "is-info");
    if (tone === "hide" || !message) {
      videoHintEl.hidden = true;
      videoHintEl.textContent = "";
      return;
    }
    videoHintEl.hidden = false;
    videoHintEl.textContent = message;
    videoHintEl.classList.add(`is-${tone}`);
  }

  function openVideoProviderForm(vendor: "happywan" | "seedance", providerId: string | null) {
    const existing = dedicatedVideoProvider(vendor, providerId);
    videoDraftVendor = vendor;
    videoDraftId = existing?.id ?? null;
    videoKeyEl.value = "";
    videoUrlEl.value = existing?.url || videoProviderDraft(vendor).url;
    if (videoAdvancedEl) videoAdvancedEl.open = false;
    paintVideoChoiceIcons();
    markVideoVendor(vendor);
    setVideoHint("hide");
    void loadVideoFormDoc();
    personalListViewEl.hidden = true;
    personalFormViewEl.hidden = true;
    videoFormViewEl.hidden = false;
    if (personalUsageViewEl) personalUsageViewEl.hidden = true;
    videoKeyEl.focus();
  }

  function setVideoBusy(busy: boolean) {
    videoSaveEl.disabled = busy;
    videoVerifyEl.disabled = busy;
    videoBackEl.disabled = busy;
  }

  async function verifyVideoForm() {
    const key = videoKeyEl.value.trim();
    if (!key) {
      setVideoHint("error", t("resources.videoNeedKey"));
      videoKeyEl.focus();
      return;
    }
    const draft = videoProviderDraft(videoDraftVendor);
    const url = videoUrlEl.value.trim() || draft.url;
    setVideoBusy(true);
    setVideoHint("busy", t("personal.verifying"));
    try {
      const report = await verifyPersonalProviderCommand({
        url,
        key,
        protocol: "openai",
      });
      if (report.ok && !report.resolved_url) {
        setVideoHint("ok", t("personal.verifyOk"));
      } else if (report.resolved_url) {
        setVideoHint("error", t("resources.videoCodingKey"));
      } else {
        setVideoHint(
          "error",
          formatProviderFailure(report.message, {
            statusCode: report.status_code,
            regionsProbed: true,
          }),
        );
      }
    } catch (error) {
      setVideoHint("error", withProviderFailure("personal.verifyFailed", error));
    } finally {
      setVideoBusy(false);
    }
  }

  async function saveVideoForm() {
    const draft = videoProviderDraft(videoDraftVendor);
    const existing = dedicatedVideoProvider(videoDraftVendor, videoDraftId);
    const key = videoKeyEl.value.trim();
    if (!existing && !key) {
      setVideoHint("error", t("resources.videoNeedKey"));
      videoKeyEl.focus();
      return;
    }
    setVideoBusy(true);
    setVideoHint("busy", t("personal.saving"));
    try {
      const url = videoUrlEl.value.trim() || existing?.url || draft.url;
      const doc = await upsertPersonalProviderCommand({
        id: existing?.id ?? null,
        name: existing?.name || draft.name,
        url,
        key,
        model: existing?.model || draft.model,
        protocol: existing?.protocol === "anthropic" ? "anthropic" : "openai",
        activate: false,
      });
      const targetId =
        existing?.id ??
        doc.providers[doc.providers.length - 1]?.id;
      if (!targetId) throw new Error("saved provider id missing");
      await selectVideoProvider(targetId);
      if (videoDraftVendor === "happywan") await setVideoModel(videoDraftModel);
      const checked = await verifyVideoKey();
      if (checked.status !== "ok" && !checked.verified) {
        videoDraftId = targetId;
        setVideoHint(
          "error",
          checked.status === "bad_key" ? t("resources.videoBadKey") : t("resources.videoUnreachable"),
        );
        await loadPersonalProviderList();
        return;
      }
      videoKeyEl.value = "";
      await loadPersonalProviderList();
      setVideoHint("hide");
      showPersonalListView();
    } catch (error) {
      setVideoHint("error", withProviderFailure("personal.applyFailed", error));
    } finally {
      setVideoBusy(false);
    }
  }

  function fillPersonalForm(item: PersonalProviderListItem) {
    personalIdEl.value = item.id;
    personalNameEl.value = item.name;
    personalUrlEl.value = item.url;
    personalModelEl.value = item.model;
    personalProtocolEl.value = item.protocol === "anthropic" ? "anthropic" : "openai";
    personalKeyEl.value = "";
    personalKeyEl.placeholder = t("personal.keyKeepHint");
    const presetId = presets.matchPresetId(item.name, item.url, item.protocol);
    if (presetId === "custom") {
      presets.applyProviderPreset("custom");
      personalNameEl.value = item.name;
      personalUrlEl.value = item.url;
      personalProtocolEl.value = item.protocol === "anthropic" ? "anthropic" : "openai";
      personalModelEl.value = item.model;
    } else {
      presets.applyProviderPreset(presetId, { forceModel: false });
      personalNameEl.value = item.name;
      personalUrlEl.value = item.url;
      personalModelEl.value = item.model;
      presets.syncGlmPlan();
      if (personalModelSelectEl) {
        if (![...personalModelSelectEl.options].some((o) => o.value === item.model)) {
          const option = document.createElement("option");
          option.value = item.model;
          option.textContent = item.model;
          personalModelSelectEl.appendChild(option);
        }
        personalModelSelectEl.value = item.model;
      }
    }
  }

  function personalFormValues(requireKey: boolean): {
    id: string | null;
    name: string;
    url: string;
    key: string;
    model: string;
    protocol: ProviderProtocol;
  } | null {
    presets.syncModelFromSelect();
    const id = personalIdEl.value.trim() || null;
    const name = personalNameEl.value.trim();
    const url = personalUrlEl.value.trim();
    const key = personalKeyEl.value.trim();
    const model = personalModelEl.value.trim();
    const protocol: ProviderProtocol =
      personalProtocolEl.value === "anthropic" ? "anthropic" : "openai";
    const missing: ProviderField[] = [];
    if (!name) missing.push("name");
    if (!url) missing.push("url");
    if (!model) missing.push("model");
    if (requireKey && !key && !id) missing.push("key");
    if (missing.length > 0) {
      setPersonalHint("error", missingProviderFieldsMessage(missing));
      return null;
    }
    return { id, name, url, key, model, protocol };
  }

  function setPersonalBusy(busy: boolean) {
    personalVerifyEl.disabled = busy;
    personalSaveEl.disabled = busy;
    personalApplyEl.disabled = busy;
    personalAddEl.disabled = busy;
    personalBackEl.disabled = busy;
    personalListEl.classList.toggle("is-busy", busy);
  }

  async function verifyPersonalProvider() {
    const values = personalFormValues(true);
    if (!values) {
      return;
    }
    if (!values.key) {
      setPersonalHint("error", missingProviderFieldsMessage(["key"]));
      return;
    }
    setPersonalBusy(true);
    setPersonalHint("busy", t("personal.verifying"));
    try {
      const report = await verifyPersonalProviderCommand({
        url: values.url,
        key: values.key,
        protocol: values.protocol,
      });
      if (report.ok) {
        if (report.resolved_url) {
          personalUrlEl.value = report.resolved_url;
          presets.syncGlmPlan();
          setPersonalHint("ok", t("personal.glmPlanSwitched"));
          return;
        }
        const presetId = personalPresetEl.value;
        const base =
          presetId !== "custom" && PROVIDER_PRESETS[presetId]
            ? presets.modelsForPresetId(presetId)
            : presets.modelsForCustomProtocol(personalProtocolEl.value);
        if (report.models_sample.length > 0) {
          presets.setModelSuggestions(
            mergeLiveModels(base, report.models_sample, personalModelEl.value),
          );
        }
        setPersonalHint("ok", t("personal.verifyOk"));
      } else {
        setPersonalHint(
          "error",
          formatProviderFailure(report.message, {
            statusCode: report.status_code,
            regionsProbed: true,
          }),
        );
      }
    } catch (error) {
      setPersonalHint("error", withProviderFailure("personal.verifyFailed", error));
    } finally {
      setPersonalBusy(false);
    }
  }

  async function upsertPersonalProvider(activate: boolean) {
    const editing = Boolean(personalIdEl.value.trim());
    const values = personalFormValues(!editing);
    if (!values) {
      return;
    }
    setPersonalBusy(true);
    setPersonalHint("busy", activate ? t("personal.applying") : t("personal.saving"));
    try {
      if (activate) {
        // Save first without activate, then activate for a proper setup report.
        const doc = await upsertPersonalProviderCommand({
          id: values.id,
          name: values.name,
          url: values.url,
          key: values.key,
          model: values.model,
          protocol: values.protocol,
          activate: false,
        });
        const targetId =
          values.id ??
          doc.providers.find((p) => p.name === values.name && p.url === values.url)?.id ??
          doc.providers[doc.providers.length - 1]?.id;
        if (!targetId) {
          throw new Error("saved provider id missing");
        }
        const report = await activatePersonalProvider({ id: targetId });
        personalKeyEl.value = "";
        await loadPersonalProviderList();
        personalListHintEl.hidden = false;
        personalListHintEl.textContent = applyOkText(report.provider_name ?? values.name);
        resetPersonalForm();
        setPersonalHint("hide");
        showPersonalListView();
        settleAfterProviderSwitch();
      } else {
        await upsertPersonalProviderCommand({
          id: values.id,
          name: values.name,
          url: values.url,
          key: values.key,
          model: values.model,
          protocol: values.protocol,
          activate: false,
        });
        const savedText = t("personal.saveOk", { name: values.name });
        personalKeyEl.value = "";
        await loadPersonalProviderStatus();
        await deps.loadModeStatus();
        personalListHintEl.hidden = false;
        personalListHintEl.textContent = savedText;
        resetPersonalForm();
        setPersonalHint("hide");
        showPersonalListView();
      }
    } catch (error) {
      setPersonalHint("error", withProviderFailure("personal.applyFailed", error));
    } finally {
      setPersonalBusy(false);
    }
  }

  async function activateProviderById(id: string) {
    if (switchInFlight) return;
    switchInFlight = true;
    switchingId = id;
    if (appState.personalProvidersDoc) renderPersonalProviderList(appState.personalProvidersDoc);
    setPersonalBusy(true);
    personalListHintEl.hidden = false;
    personalListHintEl.textContent = t("personal.applying");
    try {
      const report = await activatePersonalProvider({
        id,
      });
      switchingId = null;
      await loadPersonalProviderList();
      personalListHintEl.textContent = applyOkText(report.provider_name ?? id);
      settleAfterProviderSwitch();
    } catch (error) {
      personalListHintEl.textContent = withProviderFailure("personal.applyFailed", error);
    } finally {
      switchInFlight = false;
      if (switchingId) {
        switchingId = null;
        if (appState.personalProvidersDoc) {
          renderPersonalProviderList(appState.personalProvidersDoc);
        }
      }
      setPersonalBusy(false);
    }
  }

  async function deleteProviderById(id: string) {
    setPersonalBusy(true);
    try {
      const doc = await deletePersonalProvider({
        id,
      });
      appState.personalProvidersDoc = doc;
      await loadPersonalProviderStatus();
      personalListHintEl.textContent = t("personal.deleteOk");
      showPersonalListView();
    } catch (error) {
      personalListHintEl.textContent = withProviderFailure("personal.applyFailed", error);
    } finally {
      setPersonalBusy(false);
    }
  }

  function bindEvents() {
    personalAddEl.addEventListener("click", () => {
      openAddProviderForm();
    });

    personalBackEl.addEventListener("click", () => {
      resetPersonalForm();
      showPersonalListView();
    });

    personalModelSelectEl?.addEventListener("change", () => {
      presets.syncModelFromSelect();
    });

    personalFormEl.addEventListener("submit", (event) => {
      event.preventDefault();
      void upsertPersonalProvider(true);
    });

    videoBackEl.addEventListener("click", () => {
      setVideoHint("hide");
      showPersonalListView();
    });

    videoFormEl.addEventListener("submit", (event) => {
      event.preventDefault();
      void saveVideoForm();
    });

    videoVerifyEl.addEventListener("click", () => {
      void verifyVideoForm();
    });

    videoFormViewEl.addEventListener("click", (event) => {
      const speed = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-video-speed]");
      const nextSpeed = speed?.dataset.videoSpeed;
      if (nextSpeed === "happywan" || nextSpeed === "happywan-prime") {
        if (nextSpeed === videoDraftModel) return;
        videoDraftModel = nextSpeed;
        markVideoVendor(videoDraftVendor);
        void setVideoModel(nextSpeed).catch(() => {
          setVideoHint("error", t("resources.videoReadFailed"));
        });
        return;
      }
      const button = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-video-vendor]");
      const vendor = button?.dataset.videoVendor;
      if (vendor !== "happywan" && vendor !== "seedance") return;
      if (vendor === videoDraftVendor) return;
      rememberVideoVendor(vendor);
      setVideoHint("hide");
    });

    personalSaveEl.addEventListener("click", () => {
      void upsertPersonalProvider(false);
    });

    personalVerifyEl.addEventListener("click", () => {
      void verifyPersonalProvider();
    });

    personalPresetEl.addEventListener("change", () => {
      presets.applyProviderPreset(personalPresetEl.value, { forceModel: true });
      presets.focusAfterPreset(personalPresetEl.value);
    });

    presets.els.personalPresetPickerEl?.addEventListener("click", (event) => {
      const target = event.target as HTMLElement | null;
      const chip = target?.closest<HTMLButtonElement>(".provider-chip");
      if (!chip?.dataset.presetId) return;
      const presetId = chip.dataset.presetId;
      presets.applyProviderPreset(presetId, { forceModel: true });
      presets.focusAfterPreset(presetId);
    });

    personalProtocolEl.addEventListener("change", () => {
      presets.maybePromoteToCustomFromProtocol();
    });

    personalUrlEl.addEventListener("change", () => {
      presets.maybePromoteToCustomFromUrl();
    });

    void listen("teamups-account-changed", () => {
      void refreshOfficialAccount();
    });
    void listen<{ status?: string; message?: string }>("teamups-login-finished", (event) => {
      finishOfficialLogin(event.payload?.status || "", event.payload?.message);
    });

    document.addEventListener("visibilitychange", () => {
      if (officialBalanceWatch && document.visibilityState === "hidden") {
        officialBalanceWatch.leftApp = true;
        return;
      }
      if (document.visibilityState === "visible") void refreshOfficialAccount();
    });
    window.addEventListener("focus", () => {
      void refreshOfficialAccount();
    });

    document.addEventListener("click", (event) => {
      if (!(event.target as HTMLElement).closest(".provider-menu, .provider-menu-btn")) {
        closeProviderMenus();
      }
    });
    document.addEventListener("keydown", (event) => {
      if (event.key === "Escape") closeProviderMenus();
    });

    personalListEl.addEventListener("keydown", (event) => {
      const card = event.target as HTMLElement;
      if ((event.key === "Enter" || event.key === " ") && card.matches("li.is-pickable")) {
        event.preventDefault();
        card.click();
      }
    });

    personalListEl.addEventListener("click", (event) => {
      const button = (event.target as HTMLElement).closest<HTMLElement>("[data-action]");
      const action = button?.dataset.action;
      const id = button?.dataset.providerId;
      if (!action || !id) {
        return;
      }
      if (action === "open-menu") {
        const menu = button.parentElement?.querySelector<HTMLElement>(".provider-menu") ?? null;
        const opening = Boolean(menu?.hidden);
        closeProviderMenus();
        if (menu && opening) {
          menu.hidden = false;
          menu.closest(".provider-item")?.classList.add("is-menu-open");
        }
        return;
      }
      if (button.classList.contains("provider-menu-item") && action !== "delete-provider") {
        closeProviderMenus();
      }
      if (action === "delete-provider") {
        // First press asks; the same spot confirms, so a stray click cannot delete.
        button.dataset.action = "confirm-delete";
        button.textContent = t("personal.deleteConfirm");
        return;
      }
      if (action === "confirm-delete") {
        closeProviderMenus();
        void deleteProviderById(id);
        return;
      }
      if (action === "activate-provider") {
        void activateProviderById(id);
        return;
      }
      if (action === "official-login") {
        void startOfficialLogin();
        return;
      }
      if (action === "official-switch") {
        void switchOfficialAccount();
        return;
      }
      if (action === "official-membership") {
        openOfficialMembership();
        return;
      }
      if (action === "edit-provider") {
        const item = appState.personalProvidersDoc?.providers.find((p) => p.id === id);
        if (item) {
          fillPersonalForm(item);
          showPersonalFormView("edit");
          setPersonalHint("info", t("personal.keyKeepHint"));
        }
        return;
      }
    });

    nativeAccountListEl.addEventListener("click", (event) => {
      const button = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-action]");
      const action = button?.dataset.action;
      const runtimeId = button?.dataset.runtimeId;
      if (
        !button ||
        !runtimeId ||
        (action !== "use-subscription" &&
          action !== "use-service" &&
          action !== "resync-subscription" &&
          action !== "signout-subscription")
      ) {
        return;
      }
      void onNativeAccountAction(runtimeId, action);
    });
  }

  return {
    loadPersonalProviderStatus,
    renderPersonalProviderList,
    showPersonalListView,
    openAddProviderForm,
    beginOfficialPath,
    bindEvents,
  };
}
