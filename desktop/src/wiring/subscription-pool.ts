import { setAgentBrandIcon } from "../agent-brand";
import { isTeamEdition } from "../edition";
import { withErrorDetail } from "../friendly-error";
import { t, type MessageKey } from "../i18n";
import type { SandboxConfig, SubscriptionPoolRow } from "../types";
import {
  listSubscriptionPool,
  reclaimSubscription,
  sandboxConfig,
  saveGeminiKey,
  setSandboxAccount,
  setSubscriptionCap,
  setSubscriptionDisabled,
  setSubscriptionProxy,
  startSubscriptionLogin,
} from "../ipc";

const subscriptionPoolEl = document.querySelector<HTMLElement>("#subscription-pool")!;
const subscriptionPoolEmptyEl = document.querySelector<HTMLElement>("#subscription-pool-empty")!;
const subscriptionPoolListEl = document.querySelector<HTMLElement>("#subscription-pool-list")!;
const subscriptionPoolResultEl = document.querySelector<HTMLElement>("#subscription-pool-result")!;
const subscriptionAddEl = document.querySelector<HTMLButtonElement>("#subscription-add")!;
const subscriptionEmptyClaudeEl = document.querySelector<HTMLButtonElement>("#subscription-empty-claude")!;
const subscriptionEmptyCodexEl = document.querySelector<HTMLButtonElement>("#subscription-empty-codex")!;
const subscriptionEmptyGeminiEl = document.querySelector<HTMLButtonElement>("#subscription-empty-gemini")!;
const subscriptionLoginEl = document.querySelector<HTMLElement>("#subscription-login")!;
const subscriptionLoginBackEl = document.querySelector<HTMLButtonElement>("#subscription-login-back")!;
const subscriptionLoginHintEl = document.querySelector<HTMLElement>("#subscription-login-hint")!;
const subscriptionLoginClaudeEl = document.querySelector<HTMLButtonElement>("#subscription-login-claude")!;
const subscriptionLoginCodexEl = document.querySelector<HTMLButtonElement>("#subscription-login-codex")!;
const subscriptionLoginGeminiEl = document.querySelector<HTMLButtonElement>("#subscription-login-gemini")!;
const subscriptionLoginNameEl = document.querySelector<HTMLInputElement>("#subscription-login-name")!;
const subscriptionLoginGeminiFieldsEl = document.querySelector<HTMLElement>("#subscription-login-gemini-fields")!;
const subscriptionLoginGeminiApiEl = document.querySelector<HTMLButtonElement>("#subscription-login-gemini-api")!;
const subscriptionLoginGeminiCloudEl = document.querySelector<HTMLButtonElement>("#subscription-login-gemini-cloud")!;
const subscriptionLoginKeyEl = document.querySelector<HTMLInputElement>("#subscription-login-key")!;
const subscriptionLoginCloudFieldsEl = document.querySelector<HTMLElement>("#subscription-login-cloud-fields")!;
const subscriptionLoginProjectEl = document.querySelector<HTMLInputElement>("#subscription-login-project")!;
const subscriptionLoginLocationEl = document.querySelector<HTMLInputElement>("#subscription-login-location")!;
const subscriptionLoginStartEl = document.querySelector<HTMLButtonElement>("#subscription-login-start")!;
const subscriptionLoginResultEl = document.querySelector<HTMLElement>("#subscription-login-result")!;
const personalListViewEl = document.querySelector<HTMLElement>("#personal-list-view")!;
const subscriptionDetailEl = document.querySelector<HTMLElement>("#subscription-detail")!;
const subscriptionDetailBackEl = document.querySelector<HTMLButtonElement>("#subscription-detail-back")!;
const subscriptionDetailNameEl = document.querySelector<HTMLElement>("#subscription-detail-name")!;
const subscriptionDetailStatusEl = document.querySelector<HTMLElement>("#subscription-detail-status")!;
const subscriptionDetailMetaEl = document.querySelector<HTMLElement>("#subscription-detail-meta")!;
const subscriptionDetailHolderEl = document.querySelector<HTMLElement>("#subscription-detail-holder")!;
const subscriptionProxyEl = document.querySelector<HTMLInputElement>("#subscription-proxy")!;
const subscriptionCapEl = document.querySelector<HTMLInputElement>("#subscription-cap")!;
const subscriptionProxySaveEl = document.querySelector<HTMLButtonElement>("#subscription-proxy-save")!;
const subscriptionCapSaveEl = document.querySelector<HTMLButtonElement>("#subscription-cap-save")!;
const subscriptionDisableEl = document.querySelector<HTMLButtonElement>("#subscription-disable")!;
const subscriptionReclaimEl = document.querySelector<HTMLButtonElement>("#subscription-reclaim")!;
const subscriptionDetailResultEl = document.querySelector<HTMLElement>("#subscription-detail-result")!;
const subscriptionSandboxUseEl = document.querySelector<HTMLButtonElement>("#subscription-sandbox-use")!;

export function createSubscriptionPoolController() {
  let poolRows: SubscriptionPoolRow[] = [];
  let sandboxState: SandboxConfig = {
    enabled: false,
    claude_account: null,
    codex_account: null,
    blocker: null,
  };
  let selectedPoolName: string | null = null;
  let loginRuntime = "";
  let geminiMode: "api" | "cloud" = "api";

  function poolStatusKey(row: SubscriptionPoolRow): MessageKey {
    if (row.disabled) return "pool.status.disabled";
    if (!row.quota_known) return "pool.status.updating";
    const expires = Date.parse(row.expires_at);
    if (!Number.isNaN(expires) && expires <= Date.now()) return "pool.status.expired";
    if (row.remaining <= 0) return "pool.status.exhausted";
    if (row.holder.trim()) return "pool.status.inUse";
    return "pool.status.idle";
  }

  function renderSubscriptionPool() {
    if (!isTeamEdition()) {
      subscriptionPoolEl.hidden = true;
      closePoolDetail();
      closeSubscriptionLogin();
      return;
    }
    subscriptionPoolEl.hidden = false;
    paintEmptyKindIcons();
    subscriptionAddEl.hidden = poolRows.length === 0;
    subscriptionPoolEmptyEl.hidden = poolRows.length > 0;
    subscriptionPoolListEl.replaceChildren();
    for (const row of poolRows) {
      const item = document.createElement("li");
      item.className = `provider-item is-pickable subscription-pool-item${poolTone(row)}`;
      item.tabIndex = 0;
      item.setAttribute("role", "button");
      const open = () => openPoolDetail(row.name);
      item.addEventListener("click", open);
      item.addEventListener("keydown", (event) => {
        if (event.key !== "Enter" && event.key !== " ") return;
        event.preventDefault();
        open();
      });

      const avatar = document.createElement("span");
      avatar.className = "provider-avatar is-brand";
      avatar.setAttribute("aria-hidden", "true");
      setAgentBrandIcon(avatar, row.runtime === "codex" ? "codex" : "claude-code");

      const main = document.createElement("div");
      main.className = "provider-item-main";
      const title = document.createElement("p");
      title.className = "provider-item-title";
      const name = document.createElement("span");
      name.className = "provider-item-name";
      name.textContent = row.name;
      const status = document.createElement("span");
      status.className = `subscription-pool-status${poolTone(row)}`;
      status.textContent = t(poolStatusKey(row));
      title.append(name, status);
      if (isActiveSandboxAccount(row)) {
        const badge = document.createElement("span");
        badge.className = "provider-item-meta";
        badge.textContent = t("pool.sandboxBadge");
        title.append(badge);
      }

      const sub = document.createElement("p");
      sub.className = "provider-item-sub";
      const kind = poolKind(row.runtime);
      if (kind) {
        const chip = document.createElement("span");
        chip.className = "provider-item-meta";
        chip.textContent = kind;
        sub.append(chip);
      }
      const note = document.createElement("span");
      note.className = "provider-item-note";
      const holder = row.holder.trim() ? t("pool.holder", { name: row.holder }) : t("pool.holderNone");
      const exit = row.proxy.trim() ? t("pool.proxyExit", { proxy: row.proxy }) : t("pool.proxyLocal");
      note.textContent = isGeminiRuntime(row.runtime)
        ? `${poolKind(row.runtime)} · ${holder} · ${exit}`
        : `${t("pool.remaining", { remaining: String(row.remaining) })} · ${holder} · ${exit}`;
      sub.append(note);
      main.append(title, sub);

      const chevron = document.createElement("span");
      chevron.className = "subscription-pool-chevron";
      chevron.setAttribute("aria-hidden", "true");
      chevron.textContent = "›";

      item.append(avatar, main, chevron);
      subscriptionPoolListEl.append(item);
    }
    if (!selectedPoolName) return;
    const selected = poolRows.find((row) => row.name === selectedPoolName);
    if (!selected) {
      closePoolDetail();
      return;
    }
    paintPoolDetail(selected);
  }

  function paintEmptyKindIcons() {
    const claude = document.querySelector<HTMLElement>("#subscription-empty-claude-icon");
    const codex = document.querySelector<HTMLElement>("#subscription-empty-codex-icon");
    const gemini = document.querySelector<HTMLElement>("#subscription-empty-gemini-icon");
    if (claude) setAgentBrandIcon(claude, "claude-code");
    if (codex) setAgentBrandIcon(codex, "codex");
    if (gemini) setAgentBrandIcon(gemini, "gemini");
  }

  function isGeminiRuntime(runtime: string): boolean {
    return runtime === "gemini" || runtime === "gemini-cloud";
  }

  function poolKind(runtime: string): string {
    if (runtime === "claude-code") return t("pool.kindClaude");
    if (runtime === "codex") return t("pool.kindCodex");
    if (runtime === "gemini") return t("pool.kindGemini");
    if (runtime === "gemini-cloud") return t("pool.kindGeminiCloud");
    return "";
  }

  function poolTone(row: SubscriptionPoolRow): string {
    const key = poolStatusKey(row);
    if (key === "pool.status.inUse") return " is-in-use";
    if (key === "pool.status.exhausted" || key === "pool.status.expired" || key === "pool.status.disabled") {
      return " is-bad";
    }
    return "";
  }

  function openPoolDetail(name: string) {
    const row = poolRows.find((item) => item.name === name);
    if (!row) return;
    selectedPoolName = name;
    personalListViewEl.classList.add("is-pool-detail");
    subscriptionDetailEl.hidden = false;
    subscriptionDetailResultEl.textContent = "";
    paintPoolDetail(row);
  }

  function closePoolDetail() {
    selectedPoolName = null;
    subscriptionDetailEl.hidden = true;
    subscriptionDetailResultEl.textContent = "";
    if (subscriptionLoginEl.hidden) {
      personalListViewEl.classList.remove("is-pool-detail");
    }
  }

  function openSubscriptionLogin(runtime: string) {
    selectedPoolName = null;
    subscriptionDetailEl.hidden = true;
    subscriptionDetailResultEl.textContent = "";
    loginRuntime = runtime;
    personalListViewEl.classList.add("is-pool-detail");
    subscriptionLoginEl.hidden = false;
    subscriptionLoginNameEl.placeholder = t("pool.namePlaceholder");
    subscriptionLoginResultEl.textContent = "";
    subscriptionLoginKeyEl.value = "";
    subscriptionLoginProjectEl.value = "";
    subscriptionLoginLocationEl.value = "";
    geminiMode = "api";
    paintLoginKind();
  }

  function closeSubscriptionLogin() {
    subscriptionLoginEl.hidden = true;
    subscriptionLoginResultEl.textContent = "";
    if (subscriptionDetailEl.hidden) {
      personalListViewEl.classList.remove("is-pool-detail");
    }
  }

  function paintLoginKind() {
    const gemini = loginRuntime === "gemini";
    subscriptionLoginClaudeEl.setAttribute("aria-pressed", loginRuntime === "claude-code" ? "true" : "false");
    subscriptionLoginCodexEl.setAttribute("aria-pressed", loginRuntime === "codex" ? "true" : "false");
    subscriptionLoginGeminiEl.setAttribute("aria-pressed", gemini ? "true" : "false");
    subscriptionLoginGeminiFieldsEl.hidden = !gemini;
    subscriptionLoginCloudFieldsEl.hidden = !gemini || geminiMode !== "cloud";
    subscriptionLoginGeminiApiEl.setAttribute("aria-pressed", geminiMode === "api" ? "true" : "false");
    subscriptionLoginGeminiCloudEl.setAttribute("aria-pressed", geminiMode === "cloud" ? "true" : "false");
    subscriptionLoginHintEl.textContent = gemini ? t("pool.geminiHint") : t("pool.addHint");
    subscriptionLoginStartEl.textContent = gemini ? t("pool.geminiSave") : t("pool.loginStart");
    subscriptionLoginKeyEl.placeholder = t("pool.geminiKeyPlaceholder");
    subscriptionLoginProjectEl.placeholder = t("pool.geminiProjectPlaceholder");
    subscriptionLoginLocationEl.placeholder = t("pool.geminiLocationPlaceholder");
  }

  async function beginSubscriptionLogin() {
    const name = subscriptionLoginNameEl.value.trim();
    if (!loginRuntime) {
      subscriptionLoginResultEl.textContent = t("pool.pickKind");
      return;
    }
    if (!name) {
      subscriptionLoginResultEl.textContent = t("pool.nameRequired");
      return;
    }
    const gemini = loginRuntime === "gemini";
    if (gemini && !subscriptionLoginKeyEl.value.trim()) {
      subscriptionLoginResultEl.textContent = t("pool.geminiKeyRequired");
      return;
    }
    if (gemini && geminiMode === "cloud" && !subscriptionLoginProjectEl.value.trim()) {
      subscriptionLoginResultEl.textContent = t("pool.geminiProjectRequired");
      return;
    }
    subscriptionLoginStartEl.disabled = true;
    subscriptionLoginResultEl.textContent = gemini ? t("pool.geminiSaving") : t("pool.loginWorking");
    try {
      if (gemini) {
        await saveGeminiKey({
          name,
          mode: geminiMode,
          apiKey: subscriptionLoginKeyEl.value.trim(),
          project: subscriptionLoginProjectEl.value.trim(),
          location: subscriptionLoginLocationEl.value.trim(),
        });
      } else {
        await startSubscriptionLogin(loginRuntime, name);
      }
      subscriptionLoginNameEl.value = "";
      subscriptionLoginKeyEl.value = "";
      subscriptionLoginProjectEl.value = "";
      subscriptionLoginLocationEl.value = "";
      await loadSubscriptionPool();
      closeSubscriptionLogin();
      openPoolDetail(name);
      subscriptionDetailResultEl.textContent = gemini
        ? t("pool.geminiOk", { name })
        : t("pool.loginOk", { name });
    } catch (error) {
      subscriptionLoginResultEl.textContent = withErrorDetail(t("pool.failed"), error);
    } finally {
      subscriptionLoginStartEl.disabled = false;
      paintLoginKind();
    }
  }

  function paintPoolDetail(row: SubscriptionPoolRow) {
    subscriptionDetailNameEl.textContent = row.name;
    subscriptionDetailStatusEl.textContent = t(poolStatusKey(row));
    subscriptionDetailStatusEl.className = `subscription-pool-status${poolTone(row)}`;
    const holder = row.holder.trim() ? t("pool.holder", { name: row.holder }) : t("pool.holderNone");
    if (isGeminiRuntime(row.runtime)) {
      subscriptionDetailMetaEl.textContent = poolKind(row.runtime);
      subscriptionDetailHolderEl.textContent = holder;
    } else {
      subscriptionDetailMetaEl.textContent = `${t("pool.remaining", { remaining: String(row.remaining) })} · ${t("pool.expires", { date: row.expires_at })}`;
      subscriptionDetailHolderEl.textContent = [poolKind(row.runtime), holder].filter(Boolean).join(" · ");
    }
    subscriptionProxyEl.placeholder = t("pool.proxyPlaceholder");
    subscriptionProxyEl.value = row.proxy;
    subscriptionCapEl.placeholder = t("pool.capPlaceholder");
    subscriptionCapEl.value = row.cap == null ? "" : String(row.cap);
    subscriptionDisableEl.textContent = row.disabled ? t("pool.enable") : t("pool.disable");
    const gemini = isGeminiRuntime(row.runtime);
    const active = isActiveSandboxAccount(row);
    subscriptionSandboxUseEl.hidden = gemini;
    subscriptionSandboxUseEl.disabled = row.disabled || active;
    subscriptionSandboxUseEl.textContent = active ? t("pool.sandboxUsing") : t("pool.sandboxUse");
  }

  function isActiveSandboxAccount(row: SubscriptionPoolRow): boolean {
    if (isGeminiRuntime(row.runtime)) return false;
    if (row.runtime === "codex") return sandboxState.codex_account === row.name;
    return sandboxState.claude_account === row.name;
  }

  async function loadSubscriptionPool() {
    try {
      const [rows, cfg] = await Promise.all([listSubscriptionPool(), sandboxConfig()]);
      poolRows = rows;
      sandboxState = cfg;
      renderSubscriptionPool();
    } catch (error) {
      subscriptionPoolResultEl.textContent = withErrorDetail(t("pool.failed"), error);
    }
  }

  async function changePool(name: string, action: "disable" | "enable" | "reclaim" | "cap" | "proxy", extra?: string) {
    subscriptionDetailResultEl.textContent = "";
    try {
      if (action === "disable") {
        await setSubscriptionDisabled(name, true);
        subscriptionDetailResultEl.textContent = t("pool.disabledOk");
      } else if (action === "enable") {
        await setSubscriptionDisabled(name, false);
        subscriptionDetailResultEl.textContent = t("pool.enabledOk");
      } else if (action === "reclaim") {
        await reclaimSubscription(name);
        subscriptionDetailResultEl.textContent = extra === "idle" ? t("pool.reclaimIdle") : t("pool.reclaimOk");
      } else if (action === "cap") {
        const raw = (extra ?? "").trim();
        const cap = raw === "" ? null : Number(raw);
        if (cap != null && (!Number.isInteger(cap) || cap <= 0)) {
          subscriptionDetailResultEl.textContent = t("pool.failed");
          return;
        }
        await setSubscriptionCap(name, cap);
        subscriptionDetailResultEl.textContent = cap == null ? t("pool.capCleared") : t("pool.capOk", { cap: String(cap) });
      } else {
        const raw = (extra ?? "").trim();
        if (raw !== "" && !/^(https?:\/\/)?(\[[0-9a-fA-F:]+\]|[^/\s@:]+):\d{1,5}$/.test(raw)) {
          subscriptionDetailResultEl.textContent = t("pool.proxyInvalid");
          return;
        }
        await setSubscriptionProxy(name, raw === "" ? null : raw);
        subscriptionDetailResultEl.textContent = raw === ""
          ? t("pool.proxyCleared")
          : t("pool.proxyOk", { proxy: raw.replace(/^https?:\/\//, "") });
      }
      await loadSubscriptionPool();
    } catch (error) {
      subscriptionDetailResultEl.textContent = withErrorDetail(t("pool.failed"), error);
    }
  }

  function bindEvents() {
    subscriptionDetailBackEl.addEventListener("click", () => closePoolDetail());
    subscriptionProxySaveEl.addEventListener("click", () => {
      if (!selectedPoolName) return;
      void changePool(selectedPoolName, "proxy", subscriptionProxyEl.value);
    });
    subscriptionCapSaveEl.addEventListener("click", () => {
      if (!selectedPoolName) return;
      void changePool(selectedPoolName, "cap", subscriptionCapEl.value);
    });
    subscriptionDisableEl.addEventListener("click", () => {
      const row = poolRows.find((item) => item.name === selectedPoolName);
      if (!row) return;
      void changePool(row.name, row.disabled ? "enable" : "disable");
    });
    subscriptionReclaimEl.addEventListener("click", () => {
      const row = poolRows.find((item) => item.name === selectedPoolName);
      if (!row) return;
      void changePool(row.name, "reclaim", row.holder.trim() ? "busy" : "idle");
    });
    subscriptionSandboxUseEl.addEventListener("click", () => {
      const row = poolRows.find((item) => item.name === selectedPoolName);
      if (!row) return;
      subscriptionDetailResultEl.textContent = "";
      subscriptionSandboxUseEl.disabled = true;
      void setSandboxAccount(row.name)
        .then((next) => {
          sandboxState = next;
          renderSubscriptionPool();
          subscriptionDetailResultEl.textContent = t("pool.sandboxUseOk", { name: row.name });
        })
        .catch((error) => {
          subscriptionSandboxUseEl.disabled = false;
          subscriptionDetailResultEl.textContent = withErrorDetail(t("pool.failed"), error);
        });
    });
    subscriptionAddEl.addEventListener("click", () => openSubscriptionLogin(""));
    subscriptionEmptyClaudeEl.addEventListener("click", () => openSubscriptionLogin("claude-code"));
    subscriptionEmptyCodexEl.addEventListener("click", () => openSubscriptionLogin("codex"));
    subscriptionEmptyGeminiEl.addEventListener("click", () => openSubscriptionLogin("gemini"));
    subscriptionLoginGeminiEl.addEventListener("click", () => {
      loginRuntime = "gemini";
      paintLoginKind();
    });
    subscriptionLoginGeminiApiEl.addEventListener("click", () => {
      geminiMode = "api";
      paintLoginKind();
    });
    subscriptionLoginGeminiCloudEl.addEventListener("click", () => {
      geminiMode = "cloud";
      paintLoginKind();
    });
    subscriptionLoginBackEl.addEventListener("click", () => closeSubscriptionLogin());
    subscriptionLoginClaudeEl.addEventListener("click", () => {
      loginRuntime = "claude-code";
      paintLoginKind();
    });
    subscriptionLoginCodexEl.addEventListener("click", () => {
      loginRuntime = "codex";
      paintLoginKind();
    });
    subscriptionLoginStartEl.addEventListener("click", () => {
      void beginSubscriptionLogin();
    });
  }

  return {
    loadSubscriptionPool,
    renderSubscriptionPool,
    bindEvents,
  };
}
