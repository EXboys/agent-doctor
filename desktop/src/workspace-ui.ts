
import { open } from "@tauri-apps/plugin-dialog";
import { t } from "./i18n";
import { withErrorDetail } from "./friendly-error";
import { escapeHtml } from "./format";
import { appState } from "./app-state";
import type {
  RemoteDoctorReport,
  RemoteHostProbeStatus,
  RemoteHostRow,
  RemoteHostsDocument,
  RemoteProjectRow,
  RemoteProbeCheck,
  WorkspacesDocument,
} from "./types";
import {
  listWorkspaces,
  useWorkspace,
  initWorkspace,
  listRemoteHosts,
  listRemoteHostRows,
  listRemoteProjects,
  probeRemoteHost,
  removeRemoteHost,
  runRemoteDoctor,
  removeRemoteProject,
  bootstrapRemoteHost,
  addRemoteProject,
  openDiagnoseWindow,
  connectLinkedHost,
  disconnectLinkedHost,
  nearbySharing,
  setNearbySharing,
  thisComputerName,
  listNearbyComputers,
  pendingNearbyAsks,
  answerNearbyAsk,
  useNearbyComputer,
  setWanShare,
  accountLinkStatus,
  connectAccountComputer,
  type AccountLinkStatus,
  type TeamupsComputer,
  teamupsComputers,
  teamupsChannelPref,
  teamupsChannelSetEnabled,
  teamupsChannelSetNodeEnabled,
  teamupsChannelSetNodeRelax,
  listLinkedHostStatus,
  linkedWorkspaceDoctor,
  linkedWorkspaceFix,
} from "./ipc";

function displayComputerName(name: string): string {
  return name.replace(/\.local$/i, "").trim();
}

export interface WorkspaceUiDeps {
  onWorkspacesChanged: (doc: WorkspacesDocument) => void;
}

let deps!: WorkspaceUiDeps;

const workspaceStatusEl = document.querySelector<HTMLElement>("#workspace-status")!;
const workspaceListEl = document.querySelector<HTMLUListElement>("#workspace-list")!;
const workspaceHintEl = document.querySelector<HTMLElement>("#workspace-hint")!;
const workspaceRegisterEl = document.querySelector<HTMLButtonElement>("#workspace-register")!;
const remoteStatusEl = document.querySelector<HTMLElement>("#remote-status")!;
const nearbyListEl = document.querySelector<HTMLUListElement>("#nearby-list")!;
const nearbySelfNameEl = document.querySelector<HTMLElement>("#nearby-self-name")!;
const remotePeersCountEl = document.querySelector<HTMLElement>("#remote-peers-count");
const nodeShareEl = document.querySelector<HTMLLabelElement>("#node-share");
const nodeShareInputEl = document.querySelector<HTMLInputElement>("#node-share-input");
const nodeShareLabelEl = document.querySelector<HTMLElement>("#node-share-label");
const nodeShareHintEl = document.querySelector<HTMLElement>("#node-share-hint");
let nodeShareEpoch = 0;
const nodeRelaxRowEl = document.querySelector<HTMLElement>("#node-relax-row");
const nodeRelaxEl = document.querySelector<HTMLLabelElement>("#node-relax");
const nodeRelaxInputEl = document.querySelector<HTMLInputElement>("#node-relax-input");
const nodeRelaxLabelEl = document.querySelector<HTMLElement>("#node-relax-label");
let nodeRelaxEpoch = 0;
const nearbyShareEl = document.querySelector<HTMLLabelElement>("#nearby-share")!;
const nearbyShareInputEl = document.querySelector<HTMLInputElement>("#nearby-share-input")!;
const nearbyShareLabelEl = document.querySelector<HTMLElement>("#nearby-share-label")!;
const nearbyShareHintEl = document.querySelector<HTMLElement>("#nearby-share-hint")!;
let nearbyShareEpoch = 0;
const wanShareEl = document.querySelector<HTMLLabelElement>("#wan-share")!;
const wanShareInputEl = document.querySelector<HTMLInputElement>("#wan-share-input")!;
const wanShareLabelEl = document.querySelector<HTMLElement>("#wan-share-label")!;
const wanShareHintEl = document.querySelector<HTMLElement>("#wan-share-hint")!;
const wanHelpTextEl = document.querySelector<HTMLElement>("#wan-help-text")!;
const wanListEl = document.querySelector<HTMLUListElement>("#wan-list")!;
let wanShareEpoch = 0;
const nearbyAskEl = document.querySelector<HTMLElement>("#nearby-ask")!;
const nearbyAskTextEl = document.querySelector<HTMLElement>("#nearby-ask-text")!;
const nearbyAllowEl = document.querySelector<HTMLButtonElement>("#nearby-allow")!;
const nearbyDenyEl = document.querySelector<HTMLButtonElement>("#nearby-deny")!;
const remoteHostListEl = document.querySelector<HTMLUListElement>("#remote-host-list")!;
const remoteListEl = document.querySelector<HTMLUListElement>("#remote-list")!;
const remoteChecksEl = document.querySelector<HTMLUListElement>("#remote-checks")!;
const remoteHintEl = document.querySelector<HTMLElement>("#remote-hint")!;
const remoteBootstrapFormEl = document.querySelector<HTMLFormElement>("#remote-bootstrap-form")!;
const remoteProjectFormEl = document.querySelector<HTMLFormElement>("#remote-project-form")!;
const remoteBootstrapIdEl = document.querySelector<HTMLInputElement>("#remote-bootstrap-id")!;
const remoteBootstrapHostnameEl = document.querySelector<HTMLInputElement>("#remote-bootstrap-hostname")!;
const remoteBootstrapUserEl = document.querySelector<HTMLInputElement>("#remote-bootstrap-user")!;
const remoteBootstrapPortEl = document.querySelector<HTMLInputElement>("#remote-bootstrap-port")!;
const remoteBootstrapPasswordEl = document.querySelector<HTMLInputElement>("#remote-bootstrap-password")!;
const remoteBootstrapPathEl = document.querySelector<HTMLInputElement>("#remote-bootstrap-path");
const remoteProjectHostEl = document.querySelector<HTMLSelectElement>("#remote-project-host")!;
const remoteProjectNameEl = document.querySelector<HTMLInputElement>("#remote-project-name")!;
const remoteProjectPathEl = document.querySelector<HTMLInputElement>("#remote-project-path")!;
let remoteBusy = false;

function toRemoteId(raw: string): string {
  const cleaned = raw
    .trim()
    .replace(/[^a-zA-Z0-9_-]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 32);
  return cleaned || "vps";
}

function projectNameFromPath(path: string): string {
  const trimmed = path.replace(/\/+$/, "");
  const base = trimmed.split("/").filter(Boolean).pop() ?? "app";
  return toRemoteId(base);
}

function openRemoteAddPath(hostId?: string): void {
  const addProject = document.querySelector<HTMLDetailsElement>("#remote-add-project");
  if (!addProject) return;
  addProject.hidden = false;
  addProject.open = true;
  if (hostId) {
    remoteProjectHostEl.value = hostId;
  }
  remoteProjectPathEl.focus();
  addProject.scrollIntoView({ behavior: "smooth", block: "nearest" });
}

function renderWorkspaceManageList(doc: WorkspacesDocument): void {
  const names = Object.keys(doc.workspaces).sort();
  appState.selectedWorkspaceName = doc.active ?? appState.selectedWorkspaceName;

  workspaceRegisterEl.hidden = names.length === 0;
  if (names.length === 0) {
    workspaceListEl.innerHTML = `
      <li class="ws-manage-item">
        <div class="ws-manage-main">
          <strong>${escapeHtml(t("workspaces.none"))}</strong>
          <span>${escapeHtml(t("workspaces.noneHint"))}</span>
        </div>
        <button type="button" class="btn-primary btn-compact" data-workspace-action="register" ${appState.workspaceBusy ? "disabled" : ""}>${escapeHtml(t("workspaces.register"))}</button>
      </li>
    `;
    return;
  }

  workspaceListEl.innerHTML = names
    .map((name) => {
      const entry = doc.workspaces[name];
      const path = entry?.path ?? "";
      const isActive = name === doc.active;
      const action = isActive
        ? `<button type="button" class="btn-ghost btn-compact" data-workspace-action="diagnose" data-workspace="${escapeHtml(name)}">${escapeHtml(t("runtime.diagnose"))}</button>`
        : `<button type="button" class="btn-secondary btn-compact" data-workspace-action="use" data-workspace="${escapeHtml(name)}" ${appState.workspaceBusy ? "disabled" : ""}>${escapeHtml(t("agents.wsUse"))}</button>`;
      return `
        <li class="ws-manage-item ${isActive ? "is-active" : ""}">
          <div class="ws-manage-main">
            <div class="ws-manage-title">
              <strong>${escapeHtml(name)}</strong>
              ${isActive ? `<span class="badge ok">${escapeHtml(t("agents.wsActiveBadge"))}</span>` : ""}
            </div>
            ${path ? `<span>${escapeHtml(path)}</span>` : ""}
          </div>
          <div class="ws-manage-right">${action}</div>
        </li>
      `;
    })
    .join("");
}

function renderWorkspaces(doc: WorkspacesDocument) {
  appState.lastWorkspaces = doc;
  deps.onWorkspacesChanged(doc);
  renderWorkspaceManageList(doc);

  if (Object.keys(doc.workspaces).length === 0) {
    workspaceStatusEl.textContent = "";
    workspaceHintEl.textContent = "";
    return;
  }

  workspaceStatusEl.textContent = "";
  workspaceHintEl.textContent = "";
}

async function loadWorkspaces() {
  try {
    const doc = await listWorkspaces();
    renderWorkspaces(doc);
  } catch (error) {
    workspaceStatusEl.textContent = t("workspaces.failed");
    workspaceHintEl.textContent = withErrorDetail(t("workspaces.actionFailed"), error);
    workspaceListEl.innerHTML = "";
  }
}

async function applyWorkspace(name: string) {
  if (!name || appState.workspaceBusy) {
    return;
  }

  appState.workspaceBusy = true;
  appState.selectedWorkspaceName = name;
  renderWorkspaceManageList(appState.lastWorkspaces ?? { active: null, workspaces: {} });
  workspaceHintEl.textContent = t("workspaces.applying", { name });
  try {
    await useWorkspace({ name });
    workspaceHintEl.textContent = t("workspaces.updated", { name });
    await loadWorkspaces();
  } catch (error) {
    workspaceHintEl.textContent = withErrorDetail(t("workspaces.actionFailed"), error);
  } finally {
    appState.workspaceBusy = false;
    if (appState.lastWorkspaces) {
      renderWorkspaceManageList(appState.lastWorkspaces);
    }
  }
}

async function registerWorkspace() {
  if (appState.workspaceBusy) {
    return;
  }

  appState.workspaceBusy = true;
  workspaceRegisterEl.disabled = true;
  if (appState.lastWorkspaces) {
    renderWorkspaceManageList(appState.lastWorkspaces);
  }

  let selected: string | string[] | null;
  try {
    selected = await open({
      directory: true,
      multiple: false,
      title: t("workspaces.registerPick"),
    });
  } catch (error) {
    workspaceHintEl.textContent = withErrorDetail(t("workspaces.actionFailed"), error);
    appState.workspaceBusy = false;
    workspaceRegisterEl.disabled = false;
    if (appState.lastWorkspaces) {
      renderWorkspaceManageList(appState.lastWorkspaces);
    }
    return;
  }

  const path = Array.isArray(selected) ? selected[0] : selected;
  if (!path) {
    appState.workspaceBusy = false;
    workspaceRegisterEl.disabled = false;
    if (appState.lastWorkspaces) {
      renderWorkspaceManageList(appState.lastWorkspaces);
    }
    return;
  }

  workspaceHintEl.textContent = t("workspaces.registering");
  try {
    const report = await initWorkspace({
      path,
      name: null,
      gitRoot: true,
    });
    workspaceHintEl.textContent = report.skipped_links?.length
      ? `${t("workspaces.registered", { name: report.name })} ${t("workspaces.skippedLinks")}`
      : t("workspaces.registered", { name: report.name });
    await loadWorkspaces();
  } catch (error) {
    workspaceHintEl.textContent = withErrorDetail(t("workspaces.actionFailed"), error);
  } finally {
    appState.workspaceBusy = false;
    workspaceRegisterEl.disabled = false;
    if (appState.lastWorkspaces) {
      renderWorkspaceManageList(appState.lastWorkspaces);
    }
  }
}

async function openProjectDiagnose(): Promise<void> {
  const runtime =
    appState.activeRuntimeId ??
    appState.lastReport?.runtimes.find((item) => item.installed)?.id ??
    null;
  try {
    await openDiagnoseWindow({ runtime });
    workspaceHintEl.textContent = "";
  } catch (error) {
    workspaceHintEl.textContent = withErrorDetail(t("runtime.openFailed"), error);
  }
}


let lastRemoteProjects: RemoteProjectRow[] = [];
let lastRemoteHosts: RemoteHostRow[] = [];
const remoteProbeStatus = new Map<string, RemoteHostProbeStatus>();
const remoteProbeMessage = new Map<string, string>();
const linkedConnected = new Set<string>();

function remoteHostLabel(id: string, host: RemoteHostsDocument["hosts"][string]): string {
  if (host.hostname) {
    const user = host.user || "root";
    const port = host.port ?? 22;
    return port === 22 ? `${user}@${host.hostname}` : `${user}@${host.hostname}:${port}`;
  }
  return host.ssh_config_host || id;
}

function fillRemoteHostSelect(doc: RemoteHostsDocument): void {
  const ids = Object.keys(doc.hosts).sort();
  const previous = remoteProjectHostEl.value;
  if (ids.length === 0) {
    remoteProjectHostEl.innerHTML = `<option value="">${escapeHtml(t("remote.noHosts"))}</option>`;
    remoteProjectHostEl.disabled = true;
    return;
  }
  remoteProjectHostEl.disabled = false;
  remoteProjectHostEl.innerHTML =
    `<option value="">${escapeHtml(t("remote.selectHost"))}</option>` +
    ids
      .map((id) => {
        const label = remoteHostLabel(id, doc.hosts[id]!);
        return `<option value="${escapeHtml(id)}">${escapeHtml(id)} (${escapeHtml(label)})</option>`;
      })
      .join("");
  if (previous && ids.includes(previous)) {
    remoteProjectHostEl.value = previous;
  } else if (ids.length === 1) {
    remoteProjectHostEl.value = ids[0]!;
  }
}

function hostAction(
  hostId: string,
  action: string,
  label: string,
  kind: "primary" | "ghost" | "link" | "quiet",
): string {
  const busy = remoteBusy ? "disabled" : "";
  const id = escapeHtml(hostId);
  const text = escapeHtml(label);
  if (kind === "link" || kind === "quiet") {
    const quiet = kind === "quiet" ? " is-quiet" : "";
    return `<button type="button" class="remote-host-link${quiet}" data-remote-host-action="${action}" data-remote-host="${id}" ${busy}>${text}</button>`;
  }
  const cls = kind === "primary" ? "btn-primary btn-compact" : "btn-ghost btn-compact";
  return `<button type="button" class="${cls}" data-remote-host-action="${action}" data-remote-host="${id}" ${busy}>${text}</button>`;
}

function probeBadge(status: RemoteHostProbeStatus): { className: string; label: string } {
  switch (status) {
    case "ok":
      return { className: "ok", label: t("remote.statusOk") };
    case "fail":
      return { className: "bad", label: t("remote.statusFail") };
    case "probing":
      return { className: "warn", label: t("remote.statusProbing") };
    default:
      return { className: "muted", label: t("remote.statusUnknown") };
  }
}

function renderRemoteHostList(rows: RemoteHostRow[]): void {
  if (rows.length === 0) {
    remoteHostListEl.innerHTML = "";
    return;
  }

  remoteHostListEl.innerHTML = rows
    .map((row) => {
      const connected = linkedConnected.has(row.host_id);
      const status = remoteProbeStatus.get(row.host_id) ?? (connected ? "ok" : "unknown");
      const badge = probeBadge(status);
      const linked = connected || status === "ok";
      const detail = remoteProbeMessage.get(row.host_id);
      const note = linked
        ? t("remote.nearbyReady")
        : detail || "";
      const title = row.display_name?.trim() || row.host_id;
      const main = linked
        ? hostAction(row.host_id, "disconnect", t("remote.disconnectClient"), "ghost")
        : hostAction(row.host_id, "connect", t("remote.connectClient"), "primary");
      const links = [
        hostAction(row.host_id, "add-path", t("remote.addPath"), "link"),
        hostAction(row.host_id, "remove", t("remote.removeHost"), "quiet"),
      ];
      const badgeHtml =
        status === "unknown"
          ? ""
          : `<span class="remote-host-status ${badge.className}"><i></i>${escapeHtml(badge.label)}</span>`;
      return `
        <li class="ws-manage-item remote-host-card">
          <div class="remote-host-head">
            <div class="ws-manage-main">
              <strong>${escapeHtml(title)}</strong>
            </div>
            ${badgeHtml}
          </div>
          ${note ? `<p class="remote-host-note">${escapeHtml(note)}</p>` : ""}
          <div class="remote-host-actions">
            ${main}
            <span class="remote-host-links">${links.join("")}</span>
          </div>
        </li>
      `;
    })
    .join("");
}

let pendingAskId = "";
const answeredAskIds = new Set<string>();
let allowResult = "";

type NearbyView = {
  phase: "waiting" | "ready" | "failed";
  name: string;
  message: string;
};

const nearbyViews = new Map<string, NearbyView>();
let lastNearbyPeers: Array<{ id: string; name: string; account: string }> = [];
let lastAccountComputers: TeamupsComputer[] = [];
let selfChannelClientId = "";
let accountSignedIn: boolean | null = null;
let lastCloudNodesRefreshAt = 0;

function paintNodeRelax(enabled: boolean): void {
  if (!nodeRelaxEl || !nodeRelaxInputEl || !nodeRelaxLabelEl) return;
  nodeRelaxInputEl.checked = enabled;
  nodeRelaxInputEl.setAttribute("aria-checked", enabled ? "true" : "false");
  nodeRelaxEl.classList.toggle("is-on", enabled);
  nodeRelaxLabelEl.textContent = t(enabled ? "chat.settingsNodeRelaxOn" : "chat.settingsNodeRelaxOff");
}

function paintNodeShare(enabled: boolean): void {
  if (!nodeShareEl || !nodeShareInputEl || !nodeShareLabelEl) return;
  nodeShareInputEl.checked = enabled;
  nodeShareInputEl.setAttribute("aria-checked", enabled ? "true" : "false");
  nodeShareEl.classList.toggle("is-on", enabled);
  nodeShareLabelEl.textContent = t(enabled ? "remote.nodeOn" : "remote.nodeOff");
  if (nodeRelaxRowEl) {
    nodeRelaxRowEl.hidden = !enabled;
  }
  if (nodeShareHintEl) {
    paintQuietHint(nodeShareHintEl, accountSignedIn === false ? t("remote.shareHintOffSignedOut") : "");
  }
}

async function refreshNodeShare(): Promise<void> {
  const epoch = nodeShareEpoch;
  const relaxEpoch = nodeRelaxEpoch;
  try {
    const pref = await teamupsChannelPref();
    if (epoch !== nodeShareEpoch) return;
    selfChannelClientId = (pref.client_id || "").trim();
    paintNodeShare(Boolean(pref.enabled && pref.node_enabled));
    if (relaxEpoch === nodeRelaxEpoch) {
      paintNodeRelax(Boolean(pref.node_relax));
    }
    renderUnifiedPeers();
  } catch {
    // Ignore when channel IPC is unavailable.
  }
}

async function refreshCloudNodes(force = false): Promise<void> {
  const now = Date.now();
  if (!force && now - lastCloudNodesRefreshAt < 10_000) return;
  lastCloudNodesRefreshAt = now;
  try {
    const list = await teamupsComputers();
    lastAccountComputers = list;
    renderUnifiedPeers();
  } catch {
    // Ignore transient network errors or signed-out state.
  }
}

function nearbyClosedHint(): string {
  if (accountSignedIn === false) return t("remote.shareHintOffSignedOut");
  return "";
}

function paintQuietHint(el: HTMLElement, text: string): void {
  const next = text.trim();
  el.textContent = next;
  el.hidden = !next;
}

function nearbyEmptyText(): string {
  if (accountSignedIn === false) return t("remote.nearbyEmptySignedOut");
  return t("remote.nearbyEmpty");
}

function peerMergeKey(id: string, name: string): string {
  const normalizedName = displayComputerName(name).toLowerCase();
  return normalizedName || id.trim().toLowerCase();
}

type UnifiedPeerRow = {
  key: string;
  name: string;
  lanId?: string;
  wanId?: string;
  cloudId?: string;
  isNode: boolean;
  isLan: boolean;
  isWan: boolean;
};

function renderUnifiedPeers(): void {
  const byKey = new Map<string, UnifiedPeerRow>();
  const upsert = (id: string, rawName: string): UnifiedPeerRow => {
    const name = displayComputerName(rawName) || rawName || id;
    const key = peerMergeKey(id, name);
    let row = byKey.get(key);
    if (!row) {
      row = {
        key,
        name,
        isNode: false,
        isLan: false,
        isWan: false,
      };
      byKey.set(key, row);
    }
    return row;
  };

  for (const peer of lastNearbyPeers) {
    const row = upsert(peer.id, peer.name);
    row.lanId = peer.id;
    row.isLan = true;
  }
  for (const [id, view] of nearbyViews) {
    if (view.phase === "ready" || view.phase === "waiting") {
      const row = upsert(id, view.name);
      row.lanId = row.lanId || id;
      row.isLan = true;
    }
  }
  for (const computer of lastWanComputers) {
    const row = upsert(computer.id, computer.name);
    row.wanId = computer.id;
    row.isWan = true;
  }
  for (const computer of lastAccountComputers) {
    if (selfChannelClientId && computer.id === selfChannelClientId) continue;
    // Only include cloud-only machines if they are active nodes or already present via LAN/WAN.
    const key = peerMergeKey(computer.id, computer.name);
    if (!computer.node && !byKey.has(key)) continue;
    const row = upsert(computer.id, computer.name);
    row.cloudId = computer.id;
    if (computer.node) row.isNode = true;
  }

  const rows = [...byKey.values()].sort((a, b) => a.name.localeCompare(b.name, "zh"));
  if (remotePeersCountEl) {
    if (rows.length > 0) {
      remotePeersCountEl.textContent = t("remote.peersOnlineCount", { count: String(rows.length) });
      remotePeersCountEl.hidden = false;
    } else {
      remotePeersCountEl.hidden = true;
    }
  }

  if (rows.length === 0) {
    nearbyListEl.innerHTML = `<li class="remote-empty">${escapeHtml(nearbyEmptyText())}</li>`;
    return;
  }

  nearbyListEl.innerHTML = rows
    .map((row) => {
      const lanView = row.lanId ? nearbyViews.get(row.lanId) : undefined;
      const wanView = row.wanId ? wanViews.get(row.wanId) : undefined;
      const activeView = lanView ?? wanView;

      const badges: string[] = [];
      badges.push(
        `<span class="remote-peer-badge is-online">${escapeHtml(t("remote.badgeOnline"))}</span>`,
      );
      if (row.isLan) {
        badges.push(
          `<span class="remote-peer-badge is-lan">${escapeHtml(t("remote.badgeLan"))}</span>`,
        );
      }
      if (row.isNode) {
        badges.push(
          `<span class="remote-peer-badge is-node">${escapeHtml(t("remote.badgeNode"))}</span>`,
        );
      }
      if (row.isWan && !row.isLan) {
        badges.push(
          `<span class="remote-peer-badge">${escapeHtml(t("remote.badgeWan"))}</span>`,
        );
      }

      let noteText = activeView?.message ?? "";
      if (!noteText && row.isNode) {
        noteText = t("remote.nodeReadyNote");
      }
      const note = noteText ? `<p class="remote-peer-note">${escapeHtml(noteText)}</p>` : "";

      let button = "";
      if (row.isLan && row.lanId) {
        if (!lanView || lanView.phase === "failed") {
          button = `<button type="button" class="btn-primary btn-compact remote-peer-action" data-nearby-use="${escapeHtml(row.lanId)}">${escapeHtml(t("remote.nearbyUse"))}</button>`;
        }
      } else if (row.isWan && row.wanId) {
        const retry = wanView?.phase === "failed";
        if (!wanView || retry) {
          button = `<button type="button" class="btn-primary btn-compact remote-peer-action" data-wan-use="${escapeHtml(row.wanId)}">${escapeHtml(t(retry ? "remote.wanRetry" : "remote.wanUse"))}</button>`;
        }
      }

      return `
        <li class="remote-peer">
          <div class="remote-peer-body">
            <div class="remote-peer-head">
              <strong>${escapeHtml(row.name)}</strong>
              <span class="remote-peer-badges">${badges.join("")}</span>
            </div>
            ${note}
          </div>
          ${button}
        </li>
      `;
    })
    .join("");
}

function renderNearby(peers: Array<{ id: string; name: string; account: string }>): void {
  lastNearbyPeers = peers;
  renderUnifiedPeers();
}

function renderNearbyAsk(ask: { id: string; name: string } | undefined): void {
  if (ask && !answeredAskIds.has(ask.id)) {
    pendingAskId = ask.id;
    nearbyAskTextEl.textContent = t("remote.askText", { name: ask.name || "另一台电脑" });
    nearbyAskEl.classList.remove("is-result");
    nearbyAskEl.hidden = false;
    return;
  }
  pendingAskId = "";
  if (allowResult) {
    nearbyAskTextEl.textContent = allowResult;
    nearbyAskEl.classList.add("is-result");
    nearbyAskEl.hidden = false;
    return;
  }
  nearbyAskEl.classList.remove("is-result");
  nearbyAskEl.hidden = true;
  nearbyAskTextEl.textContent = "";
}

function paintNearbyShare(enabled: boolean): void {
  nearbyShareInputEl.checked = enabled;
  nearbyShareInputEl.setAttribute("aria-checked", enabled ? "true" : "false");
  nearbyShareEl.classList.toggle("is-on", enabled);
  nearbyShareLabelEl.textContent = t(enabled ? "remote.shareOpen" : "remote.shareClosed");
  paintQuietHint(nearbyShareHintEl, enabled ? t("remote.shareHint") : nearbyClosedHint());
}

type WanView = NearbyView;
const wanViews = new Map<string, WanView>();
const wanFails = new Map<string, number>();
const wanBusy = new Set<string>();
let lastWanComputers: Array<{ id: string; name: string; connected: boolean }> = [];

function wanFailureMessage(kind: string): string {
  if (kind === "client") return t("remote.wanClient");
  if (kind === "lan") return t("remote.wanSameLan");
  if (kind === "off") return t("remote.wanUnavailable");
  if (kind === "ssh") return t("remote.wanFailed");
  return t("remote.wanFailed");
}

function renderWan(): void {
  renderUnifiedPeers();
}

function paintWanShare(status: AccountLinkStatus): void {
  wanShareInputEl.checked = status.sharing;
  wanShareInputEl.setAttribute("aria-checked", status.sharing ? "true" : "false");
  wanShareEl.classList.toggle("is-on", status.sharing);
  wanShareLabelEl.textContent = t(status.sharing ? "remote.wanOn" : "remote.wanOff");
  let hint = status.sharing && !status.publicIp ? t("remote.wanAddressWait") : "";
  if (status.sharing && !status.keysReady) {
    hint = t("remote.wanKeys");
  }
  paintQuietHint(wanShareHintEl, hint);
  wanHelpTextEl.textContent = status.sharing
    ? status.publicIp
      ? t("remote.wanHelpOnIp", { ip: status.publicIp })
      : t("remote.wanHelpOn")
    : t("remote.wanHelpOff");
  accountSignedIn = status.signedIn;
  paintNearbyShare(nearbyShareInputEl.checked);
  if (nodeShareInputEl) paintNodeShare(nodeShareInputEl.checked);
  if (!status.signedIn) {
    lastWanComputers = [];
    lastAccountComputers = [];
    renderUnifiedPeers();
    return;
  }
  lastWanComputers = status.computers;
  for (const computer of status.computers) {
    if (!computer.connected) continue;
    const view = wanViews.get(computer.id);
    if (view?.phase === "waiting") continue;
    if (view?.phase === "ready") continue;
    wanViews.set(computer.id, {
      phase: "ready",
      name: computer.name,
      message: t("remote.wanReady", { name: computer.name }),
    });
  }
  renderWan();
}

async function connectWan(id: string, name: string): Promise<void> {
  if (wanBusy.has(id)) return;
  wanBusy.add(id);
  wanViews.set(id, {
    phase: "waiting",
    name,
    message: t("remote.wanConnecting"),
  });
  renderWan();
  try {
    const report = await connectAccountComputer({ id });
    if (!report.ok) {
      wanFails.set(id, (wanFails.get(id) ?? 0) + 1);
      wanViews.set(id, {
        phase: "failed",
        name,
        message: wanFailureMessage(report.kind),
      });
      renderWan();
      return;
    }
    wanFails.delete(id);
    const connectedName = report.computerName || name;
    wanViews.set(id, {
      phase: "ready",
      name: connectedName,
      message: t("remote.wanReady", { name: connectedName }),
    });
    renderWan();
  } catch {
    wanFails.set(id, (wanFails.get(id) ?? 0) + 1);
    wanViews.set(id, {
      phase: "failed",
      name,
      message: t("remote.wanFailed"),
    });
    renderWan();
  } finally {
    wanBusy.delete(id);
  }
}

async function refreshWan(): Promise<void> {
  const epoch = wanShareEpoch;
  try {
    const status = await accountLinkStatus();
    if (epoch !== wanShareEpoch) return;
    paintWanShare(status);
    if (!status.signedIn) return;
    const ids = new Set(status.computers.map((computer) => computer.id));
    for (const id of [...wanFails.keys()]) {
      if (!ids.has(id)) wanFails.delete(id);
    }
    for (const computer of status.computers) {
      if (computer.connected || wanBusy.has(computer.id)) continue;
      if ((wanFails.get(computer.id) ?? 0) >= 2) continue;
      const view = wanViews.get(computer.id);
      if (view?.phase === "ready" || view?.phase === "waiting") continue;
      void connectWan(computer.id, computer.name);
    }
  } catch {
    // A missed read leaves the list where the last one put it.
  }
}

async function adoptLiveNearby(): Promise<void> {
  let statuses: Awaited<ReturnType<typeof listLinkedHostStatus>>;
  try {
    statuses = await listLinkedHostStatus();
  } catch {
    return;
  }
  let changed = false;
  for (const status of statuses) {
    if (!status.connected || !status.hostId.startsWith("lan-")) continue;
    const id = status.hostId.slice("lan-".length);
    const view = nearbyViews.get(id);
    if (view?.phase === "waiting" || view?.phase === "ready") continue;
    const name = status.computerName || status.displayName || id;
    nearbyViews.set(id, {
      phase: "ready",
      name,
      message: t("remote.nearbyReady", { name }),
    });
    changed = true;
  }
  if (changed) renderNearby(lastNearbyPeers);
}

async function refreshNearby(): Promise<void> {
  try {
    const [peers, asks] = await Promise.all([listNearbyComputers(), pendingNearbyAsks()]);
    renderNearby(
      peers.map((peer) => ({ id: peer.id, name: peer.name, account: peer.account ?? "" })),
    );
    renderNearbyAsk(asks[0]);
    void adoptLiveNearby();
  } catch {
    // The list stays as it was if this refresh misses.
  }
  try {
    const name = (await thisComputerName()).trim();
    if (name) {
      nearbySelfNameEl.hidden = false;
      nearbySelfNameEl.textContent = displayComputerName(name);
    }
  } catch {
    // The card title still names this computer.
  }
  const epoch = nearbyShareEpoch;
  try {
    const enabled = await nearbySharing();
    if (epoch === nearbyShareEpoch) paintNearbyShare(enabled);
  } catch {
    // A missed read leaves the switch where the last tap put it.
  }
}

async function useNearbyComputerUi(id: string, name: string): Promise<void> {
  if (remoteBusy) return;
  remoteBusy = true;
  const sameAccount = Boolean(lastNearbyPeers.find((peer) => peer.id === id)?.account);
  nearbyViews.set(id, {
    phase: "waiting",
    name,
    message: t(sameAccount ? "remote.nearbyConnecting" : "remote.nearbyWaiting"),
  });
  renderNearby(lastNearbyPeers);
  try {
    const report = await useNearbyComputer({ id });
    if (!report.ok) {
      const message = report.message.split(/\r?\n/).map((line) => line.trim()).find(Boolean) || t("remote.nearbyFailed");
      nearbyViews.set(id, { phase: "failed", name, message });
      renderNearby(lastNearbyPeers);
      return;
    }
    const connectedName = report.computerName || name;
    nearbyViews.set(id, {
      phase: "ready",
      name: connectedName,
      message: t("remote.nearbyReady", { name: connectedName }),
    });
    renderNearby(lastNearbyPeers);
  } catch (error) {
    nearbyViews.set(id, {
      phase: "failed",
      name,
      message: withErrorDetail(t("remote.nearbyFailed"), error),
    });
    renderNearby(lastNearbyPeers);
  } finally {
    remoteBusy = false;
  }
}

async function connectLinkedHostUi(hostId: string): Promise<void> {
  if (remoteBusy) return;
  remoteBusy = true;
  remoteProbeStatus.set(hostId, "probing");
  remoteProbeMessage.delete(hostId);
  renderRemoteHostList(lastRemoteHosts);
  remoteHintEl.textContent = t("remote.connectClientRunning");
  try {
    const report = await connectLinkedHost({ id: hostId });
    remoteProbeStatus.set(hostId, report.ok ? "ok" : "fail");
    remoteProbeMessage.set(
      hostId,
      report.ok ? t("remote.nearbyReady") : hostConnectFailMessage(report.message),
    );
    remoteHintEl.textContent = report.ok
      ? t("remote.connectClientOk", { name: report.computerName || hostId })
      : hostConnectFailMessage(report.message);
    await loadRemoteProjects();
  } catch (error) {
    remoteProbeStatus.set(hostId, "fail");
    remoteProbeMessage.set(hostId, t("remote.connectClientFail"));
    remoteHintEl.textContent = withErrorDetail(t("remote.connectClientFail"), error);
  } finally {
    remoteBusy = false;
    renderRemoteHostList(lastRemoteHosts);
  }
}

async function linkedDoctorUi(hostId: string): Promise<void> {
  if (remoteBusy) return;
  remoteBusy = true;
  remoteHintEl.textContent = t("remote.linkedDoctorRunning");
  try {
    const report = await linkedWorkspaceDoctor({ hostId });
    remoteHintEl.textContent = t("remote.linkedDoctorOk", { message: report.message });
  } catch (error) {
    remoteHintEl.textContent = withErrorDetail(t("remote.doctorFailed"), error);
  } finally {
    remoteBusy = false;
  }
}

async function linkedFixUi(hostId: string): Promise<void> {
  if (remoteBusy) return;
  remoteBusy = true;
  remoteHintEl.textContent = t("remote.linkedFixRunning");
  try {
    const report = await linkedWorkspaceFix({ hostId, migrateClaudeMcp: false });
    remoteHintEl.textContent = t("remote.linkedFixOk", { message: report.message });
  } catch (error) {
    remoteHintEl.textContent = withErrorDetail(t("remote.doctorFailed"), error);
  } finally {
    remoteBusy = false;
  }
}

function hostConnectFailMessage(raw: string): string {
  const text = raw.trim();
  if (!text || /客户端|SSH|端口|远程登录|路由器|\b22\b/.test(text)) {
    return t("remote.connectClientFail");
  }
  return text;
}

function renderRemoteList(_rows: RemoteProjectRow[]): void {
  remoteListEl.hidden = true;
  remoteListEl.innerHTML = "";
}

function remoteCheckClass(status: RemoteProbeCheck["status"]): string {
  if (status === "pass") return "pass";
  if (status === "warn" || status === "not_checked") return "warn";
  if (status === "fail") return "fail";
  return "pass";
}

function remoteCheckLabel(status: RemoteProbeCheck["status"]): string {
  switch (status) {
    case "pass":
      return t("repair.pass");
    case "warn":
    case "not_checked":
      return t("repair.warn");
    case "fail":
      return t("repair.fail");
    default:
      return "—";
  }
}

function renderRemoteChecks(report: RemoteDoctorReport): void {
  const items: Array<{ title: string; message: string; status: RemoteProbeCheck["status"] }> = [];
  for (const check of report.checks) {
    if (check.status === "not_applicable") continue;
    items.push({
      title: check.title,
      message: check.details.length
        ? `${check.message} · ${check.details.join(" · ")}`
        : check.message,
      status: check.status,
    });
  }
  for (const runtime of report.runtimes) {
    for (const check of runtime.checks) {
      if (check.status === "not_applicable") continue;
      items.push({
        title: `${runtime.display_name}: ${check.title}`,
        message: check.details.length
          ? `${check.message} · ${check.details.join(" · ")}`
          : check.message,
        status: check.status,
      });
    }
  }

  if (items.length === 0) {
    remoteChecksEl.hidden = true;
    remoteChecksEl.innerHTML = "";
    return;
  }

  remoteChecksEl.hidden = false;
  remoteChecksEl.innerHTML = items
    .map(
      (check) => `
        <li class="repair-check">
          <span class="repair-check-status ${remoteCheckClass(check.status)}">${escapeHtml(remoteCheckLabel(check.status))}</span>
          <span class="repair-check-body">
            <strong>${escapeHtml(check.title)}</strong>
            <span>${escapeHtml(check.message)}</span>
          </span>
        </li>
      `,
    )
    .join("");

  let pass = 0;
  let warn = 0;
  let fail = 0;
  for (const check of items) {
    if (check.status === "pass") pass += 1;
    else if (check.status === "fail") fail += 1;
    else warn += 1;
  }
  let summary = t("remote.doctorSummary", {
    pass: String(pass),
    warn: String(warn),
    fail: String(fail),
  });
  if (report.report_path) {
    summary += ` · ${t("remote.reportSaved", { path: report.report_path })}`;
  }
  remoteHintEl.textContent = summary;
}

async function loadRemoteProjects(): Promise<void> {
  try {
    const [hostsDoc, hostRows, projects, statuses] = await Promise.all([
      listRemoteHosts(),
      listRemoteHostRows(),
      listRemoteProjects(),
      listLinkedHostStatus().catch(() => []),
    ]);
    const known = new Set(hostRows.map((row) => row.host_id));
    for (const id of [...remoteProbeStatus.keys()]) {
      if (!known.has(id)) {
        remoteProbeStatus.delete(id);
        remoteProbeMessage.delete(id);
      }
    }
    linkedConnected.clear();
    for (const status of statuses) {
      if (status.connected) linkedConnected.add(status.hostId);
    }
    lastRemoteHosts = hostRows;
    lastRemoteProjects = projects;
    fillRemoteHostSelect(hostsDoc);
    renderRemoteHostList(hostRows);
    renderRemoteList(projects);
    remoteStatusEl.textContent = "";
  } catch (error) {
    remoteStatusEl.textContent = withErrorDetail(t("remote.doctorFailed"), error);
    remoteHostListEl.innerHTML = "";
    remoteListEl.innerHTML = "";
  }
}

async function probeRemoteHostUi(id: string): Promise<void> {
  if (!id || remoteBusy) return;
  remoteBusy = true;
  remoteProbeStatus.set(id, "probing");
  remoteProbeMessage.delete(id);
  renderRemoteHostList(lastRemoteHosts);
  renderRemoteList(lastRemoteProjects);
  remoteHintEl.textContent = t("remote.probeRunning", { id });
  // Let the "检测中…" paint before the IPC call.
  await new Promise<void>((resolve) => {
    window.setTimeout(() => resolve(), 0);
  });
  try {
    const report = await probeRemoteHost({ id });
    remoteProbeStatus.set(id, report.ok ? "ok" : "fail");
    remoteProbeMessage.set(id, report.message);
    remoteHintEl.textContent = report.ok
      ? t("remote.probeOk", { id: report.host_id, target: report.target })
      : t("remote.probeFail", { id: report.host_id, error: report.message });
  } catch (error) {
    remoteProbeStatus.set(id, "fail");
    remoteProbeMessage.set(id, String(error));
    remoteHintEl.textContent = withErrorDetail(t("remote.probeFail", { id }), error);
  } finally {
    remoteBusy = false;
    renderRemoteHostList(lastRemoteHosts);
    renderRemoteList(lastRemoteProjects);
  }
}

async function removeRemoteHostUi(id: string): Promise<void> {
  if (!id || remoteBusy) return;
  remoteBusy = true;
  try {
    await removeRemoteHost({ id });
    remoteProbeStatus.delete(id);
    remoteProbeMessage.delete(id);
    await loadRemoteProjects();
    remoteHintEl.textContent = "";
  } catch (error) {
    remoteHintEl.textContent = withErrorDetail(t("remote.removeHostFailed"), error);
  } finally {
    remoteBusy = false;
    renderRemoteHostList(lastRemoteHosts);
    renderRemoteList(lastRemoteProjects);
  }
}

async function runRemoteDoctorUi(target: string): Promise<void> {
  if (!target || remoteBusy) return;
  remoteBusy = true;
  renderRemoteHostList(lastRemoteHosts);
  renderRemoteList(lastRemoteProjects);
  remoteHintEl.textContent = t("remote.doctorRunning");
  try {
    const report = await runRemoteDoctor({
      target,
      runtime: null,
    });
    renderRemoteChecks(report);
  } catch (error) {
    remoteChecksEl.hidden = true;
    remoteChecksEl.innerHTML = "";
    remoteHintEl.textContent = withErrorDetail(t("remote.doctorFailed"), error);
  } finally {
    remoteBusy = false;
    renderRemoteHostList(lastRemoteHosts);
    renderRemoteList(lastRemoteProjects);
  }
}

async function removeRemoteProjectUi(host: string, project: string): Promise<void> {
  if (remoteBusy) return;
  remoteBusy = true;
  try {
    await removeRemoteProject({ host, name: project });
    await loadRemoteProjects();
    remoteHintEl.textContent = "";
  } catch (error) {
    remoteHintEl.textContent = withErrorDetail(t("remote.removeFailed"), error);
  } finally {
    remoteBusy = false;
    renderRemoteHostList(lastRemoteHosts);
    renderRemoteList(lastRemoteProjects);
  }
}

export interface WorkspaceUiApi {
  loadWorkspaces: () => Promise<void>;
  loadRemoteProjects: () => Promise<void>;
  renderWorkspaces: (doc: WorkspacesDocument) => void;
  registerProject: () => Promise<void>;
  getLastWorkspaces: () => WorkspacesDocument | null;
  reloadLocale: () => void;
}

export function initWorkspaceUi(d: WorkspaceUiDeps): WorkspaceUiApi {
  deps = d;

  workspaceRegisterEl.addEventListener("click", () => {
    void registerWorkspace();
  });

  workspaceListEl.addEventListener("click", (event) => {
    const button = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-workspace-action]");
    if (!button) {
      return;
    }
    const name = button.dataset.workspace;
    const action = button.dataset.workspaceAction;
    if (action === "register") {
      void registerWorkspace();
      return;
    }
    if (!name || !action) {
      return;
    }
    if (action === "use") {
      void applyWorkspace(name);
      return;
    }
    if (action === "diagnose") {
      void openProjectDiagnose();
    }
  });

  wanShareInputEl.addEventListener("change", () => {
    const next = wanShareInputEl.checked;
    const epoch = ++wanShareEpoch;
    wanShareInputEl.setAttribute("aria-checked", next ? "true" : "false");
    wanShareEl.classList.toggle("is-on", next);
    wanShareLabelEl.textContent = t(next ? "remote.wanOn" : "remote.wanOff");
    paintQuietHint(wanShareHintEl, next ? t("remote.wanAddressWait") : "");
    wanHelpTextEl.textContent = t(next ? "remote.wanHelpOn" : "remote.wanHelpOff");
    void setWanShare({ enabled: next })
      .then(() => {
        if (epoch === wanShareEpoch) void refreshWan();
      })
      .catch(() => {
        if (epoch !== wanShareEpoch) return;
        wanShareInputEl.checked = !next;
        paintQuietHint(wanShareHintEl, t("remote.wanShareFailed"));
      });
  });

  wanListEl.addEventListener("click", (event) => {
    const button = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-wan-use]");
    if (!button?.dataset.wanUse) return;
    const id = button.dataset.wanUse;
    wanFails.delete(id);
    const name = button.closest("li")?.querySelector("strong")?.textContent?.trim() || "";
    void connectWan(id, name);
  });

  nearbyShareInputEl.addEventListener("change", () => {
    const next = nearbyShareInputEl.checked;
    const epoch = ++nearbyShareEpoch;
    paintNearbyShare(next);
    void setNearbySharing({ enabled: next })
      .then(() => {
        if (epoch === nearbyShareEpoch) paintNearbyShare(next);
      })
      .catch(() => {
        if (epoch !== nearbyShareEpoch) return;
        paintNearbyShare(!next);
        paintQuietHint(nearbyShareHintEl, t("remote.shareFailed"));
      });
  });

  nodeShareInputEl?.addEventListener("change", () => {
    const next = nodeShareInputEl.checked;
    const epoch = ++nodeShareEpoch;
    paintNodeShare(next);
    const apply = async () => {
      if (next) {
        await teamupsChannelSetEnabled(true);
      }
      await teamupsChannelSetNodeEnabled(next);
    };
    void apply()
      .then(() => {
        if (epoch !== nodeShareEpoch) return;
        paintNodeShare(next);
        void refreshCloudNodes(true);
      })
      .catch(() => {
        if (epoch !== nodeShareEpoch) return;
        paintNodeShare(!next);
        if (nodeShareHintEl) paintQuietHint(nodeShareHintEl, t("remote.nodeFailed"));
      });
  });

  nodeRelaxInputEl?.addEventListener("change", () => {
    const next = nodeRelaxInputEl.checked;
    const epoch = ++nodeRelaxEpoch;
    paintNodeRelax(next);
    void teamupsChannelSetNodeRelax(next)
      .then(() => {
        if (epoch === nodeRelaxEpoch) paintNodeRelax(next);
      })
      .catch(() => {
        if (epoch !== nodeRelaxEpoch) return;
        paintNodeRelax(!next);
      });
  });

  nearbyListEl.addEventListener("click", (event) => {
    const nearbyBtn = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-nearby-use]");
    if (nearbyBtn?.dataset.nearbyUse) {
      const name = nearbyBtn.closest("li")?.querySelector("strong")?.textContent?.trim() || "";
      void useNearbyComputerUi(nearbyBtn.dataset.nearbyUse, name);
      return;
    }
    const wanBtn = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-wan-use]");
    if (wanBtn?.dataset.wanUse) {
      const id = wanBtn.dataset.wanUse;
      wanFails.delete(id);
      const name = wanBtn.closest("li")?.querySelector("strong")?.textContent?.trim() || "";
      void connectWan(id, name);
    }
  });

  nearbyAllowEl.addEventListener("click", () => {
    if (!pendingAskId) return;
    const id = pendingAskId;
    answeredAskIds.add(id);
    allowResult = t("remote.askAllowed");
    renderNearbyAsk(undefined);
    void answerNearbyAsk({ id, allow: true })
      .then(() => refreshNearby())
      .catch(() => {
        answeredAskIds.delete(id);
        allowResult = t("remote.askFailed");
        renderNearbyAsk(undefined);
      });
  });

  nearbyDenyEl.addEventListener("click", () => {
    if (!pendingAskId) return;
    const id = pendingAskId;
    answeredAskIds.add(id);
    allowResult = t("remote.askDenied");
    renderNearbyAsk(undefined);
    void answerNearbyAsk({ id, allow: false }).then(() => refreshNearby());
  });

  void refreshNearby();
  void refreshWan();
  void refreshNodeShare();
  void refreshCloudNodes(true);
  window.setInterval(() => {
    void refreshNearby();
    void refreshWan();
    void refreshNodeShare();
    void refreshCloudNodes();
  }, 3000);

  remoteHostListEl.addEventListener("click", (event) => {
    const button = (event.target as HTMLElement).closest<HTMLButtonElement>(
      "[data-remote-host-action]",
    );
    if (!button) {
      return;
    }
    const action = button.dataset.remoteHostAction;
    const host = button.dataset.remoteHost;
    if (!action || !host) {
      return;
    }
    if (action === "probe") {
      void probeRemoteHostUi(host);
      return;
    }
    if (action === "connect") {
      void connectLinkedHostUi(host);
      return;
    }
    if (action === "disconnect") {
      void disconnectLinkedHost({ id: host })
        .then(() => {
          remoteProbeStatus.delete(host);
          remoteProbeMessage.delete(host);
          linkedConnected.delete(host);
          remoteHintEl.textContent = "";
          return loadRemoteProjects();
        })
        .catch((error) => {
          remoteHintEl.textContent = withErrorDetail(t("remote.removeFailed"), error);
        });
      return;
    }
    if (action === "linked-doctor") {
      void linkedDoctorUi(host);
      return;
    }
    if (action === "linked-fix") {
      void linkedFixUi(host);
      return;
    }
    if (action === "add-path") {
      openRemoteAddPath(host);
      return;
    }
    if (action === "doctor") {
      const target = button.dataset.remoteTarget;
      if (target) {
        void runRemoteDoctorUi(target);
      } else {
        remoteHintEl.textContent = t("remote.needPath");
        openRemoteAddPath(host);
      }
      return;
    }
    if (action === "remove") {
      void removeRemoteHostUi(host);
    }
  });

  remoteListEl.addEventListener("click", (event) => {
    const button = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-remote-action]");
    if (!button) {
      return;
    }
    const action = button.dataset.remoteAction;
    if (action === "doctor") {
      const target = button.dataset.remoteTarget;
      if (target) {
        void runRemoteDoctorUi(target);
      }
      return;
    }
    if (action === "remove") {
      const host = button.dataset.remoteHost;
      const project = button.dataset.remoteProject;
      if (host && project) {
        void removeRemoteProjectUi(host, project);
      }
    }
  });

  remoteBootstrapFormEl.addEventListener("submit", (event) => {
    event.preventDefault();
    const displayName = remoteBootstrapIdEl.value.trim();
    const id = toRemoteId(displayName);
    const hostname = remoteBootstrapHostnameEl.value.trim();
    const user = remoteBootstrapUserEl.value.trim();
    const port = Number(remoteBootstrapPortEl.value) || 22;
    const password = remoteBootstrapPasswordEl.value;
    const projectPath = remoteBootstrapPathEl?.value.trim() ?? "";
    if (!displayName || !hostname || !user || !password || remoteBusy) {
      return;
    }
    remoteBusy = true;
    remoteHintEl.textContent = t("remote.bootstrapRunning");
    void (async () => {
      try {
        const doc = await bootstrapRemoteHost({
          id,
          hostname,
          user,
          port,
          password,
        });
        if (projectPath.startsWith("/")) {
          try {
            await addRemoteProject({
              host: id,
              name: projectNameFromPath(projectPath),
              path: projectPath,
              runtimes: [],
            });
          } catch (pathError) {
            remoteHintEl.textContent = t("remote.projectFailed", { error: String(pathError) });
          }
        }
        remoteBootstrapIdEl.value = "";
        remoteBootstrapHostnameEl.value = "";
        remoteBootstrapUserEl.value = "root";
        remoteBootstrapPortEl.value = "22";
        remoteBootstrapPasswordEl.value = "";
        if (remoteBootstrapPathEl) {
          remoteBootstrapPathEl.value = "";
        }
        const target = doc.hosts[id] ? remoteHostLabel(id, doc.hosts[id]!) : hostname;
        remoteProbeStatus.set(id, "ok");
        remoteProbeMessage.set(id, t("remote.statusOk"));
        remoteHintEl.textContent = t("remote.bootstrapSaved", { id, target });
        await loadRemoteProjects();
        const bootstrap = document.querySelector<HTMLDetailsElement>("#remote-bootstrap-host");
        if (bootstrap) {
          bootstrap.open = false;
        }
      } catch (error) {
        remoteHintEl.textContent = withErrorDetail(t("remote.bootstrapFailed"), error);
      } finally {
        remoteBusy = false;
        renderRemoteHostList(lastRemoteHosts);
        renderRemoteList(lastRemoteProjects);
      }
    })();
  });

  remoteProjectFormEl.addEventListener("submit", (event) => {
    event.preventDefault();
    const host = remoteProjectHostEl.value.trim();
    const name = remoteProjectNameEl.value.trim();
    const path = remoteProjectPathEl.value.trim();
    if (!host || !name || !path || remoteBusy) {
      return;
    }
    remoteBusy = true;
    void (async () => {
      try {
        await addRemoteProject({
          host,
          name,
          path,
          runtimes: [],
        });
        const target = `${host}/${name}`;
        remoteProjectNameEl.value = "";
        remoteProjectPathEl.value = "";
        remoteHintEl.textContent = t("remote.projectSaved", { target });
        await loadRemoteProjects();
        const addProject = document.querySelector<HTMLDetailsElement>("#remote-add-project");
        if (addProject) {
          addProject.open = false;
          addProject.hidden = true;
        }
      } catch (error) {
        remoteHintEl.textContent = withErrorDetail(t("remote.projectFailed"), error);
      } finally {
        remoteBusy = false;
        renderRemoteHostList(lastRemoteHosts);
        renderRemoteList(lastRemoteProjects);
      }
    })();
  });

  return {
    loadWorkspaces,
    loadRemoteProjects,
    renderWorkspaces,
    registerProject: registerWorkspace,
    getLastWorkspaces: () => appState.lastWorkspaces,
    reloadLocale: () => {
      if (appState.lastWorkspaces) {
        renderWorkspaces(appState.lastWorkspaces);
      }
      renderRemoteHostList(lastRemoteHosts);
      renderRemoteList(lastRemoteProjects);
      void refreshNearby();
      void refreshWan();
    },
  };
}
