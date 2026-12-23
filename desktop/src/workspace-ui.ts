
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
  listLinkedHostStatus,
  linkedListWorkspaces,
  linkedWorkspaceDoctor,
  linkedWorkspaceFix,
} from "./ipc";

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
const nearbyShareEl = document.querySelector<HTMLLabelElement>("#nearby-share")!;
const nearbyShareInputEl = document.querySelector<HTMLInputElement>("#nearby-share-input")!;
const nearbyShareLabelEl = document.querySelector<HTMLElement>("#nearby-share-label")!;
const nearbyShareHintEl = document.querySelector<HTMLElement>("#nearby-share-hint")!;
let nearbyShareEpoch = 0;
const wanShareEl = document.querySelector<HTMLLabelElement>("#wan-share")!;
const wanShareInputEl = document.querySelector<HTMLInputElement>("#wan-share-input")!;
const wanShareLabelEl = document.querySelector<HTMLElement>("#wan-share-label")!;
const wanShareHintEl = document.querySelector<HTMLElement>("#wan-share-hint")!;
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
      const status = remoteProbeStatus.get(row.host_id) ?? "unknown";
      const badge = probeBadge(status);
      const detail = remoteProbeMessage.get(row.host_id);
      const projects =
        row.project_count > 0
          ? t("remote.projectsCount", { count: String(row.project_count) })
          : "";
      const note = [projects, detail].filter(Boolean).join(" · ");
      const title = row.display_name?.trim() || row.host_id;
      const address = row.target.trim();
      const linked = row.linked_client === true;
      const main = linked
        ? `${hostAction(row.host_id, "linked-doctor", t("remote.linkedDoctor"), "primary")}
           ${hostAction(row.host_id, "linked-fix", t("remote.linkedFix"), "ghost")}`
        : hostAction(row.host_id, "probe", t("remote.probe"), "primary");
      const links = linked
        ? [
            hostAction(row.host_id, "disconnect", t("remote.disconnectClient"), "link"),
            hostAction(row.host_id, "add-path", t("remote.addPath"), "link"),
            hostAction(row.host_id, "remove", t("remote.removeHost"), "quiet"),
          ]
        : [
            hostAction(row.host_id, "connect", t("remote.connectClient"), "link"),
            hostAction(row.host_id, "add-path", t("remote.addPath"), "link"),
            hostAction(row.host_id, "remove", t("remote.removeHost"), "quiet"),
          ];
      return `
        <li class="ws-manage-item remote-host-card">
          <div class="remote-host-head">
            <div class="ws-manage-main">
              <strong>${escapeHtml(title)}</strong>
              <span>${escapeHtml(address)}</span>
            </div>
            <span class="remote-host-status ${badge.className}"><i></i>${escapeHtml(badge.label)}</span>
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
  projects: Array<{ name: string; path: string }>;
};

const nearbyViews = new Map<string, NearbyView>();
let lastNearbyPeers: Array<{ id: string; name: string; account: string }> = [];
let accountSignedIn: boolean | null = null;

function nearbyHostId(id: string): string {
  return id.startsWith("lan-") ? id : `lan-${id}`;
}

function nearbyClosedHint(): string {
  if (accountSignedIn === false) return t("remote.shareHintOffSignedOut");
  return t("remote.shareHintOff");
}

function nearbyEmptyText(): string {
  if (accountSignedIn === false) return t("remote.nearbyEmptySignedOut");
  return t("remote.nearbyEmpty");
}

function renderNearby(peers: Array<{ id: string; name: string; account: string }>): void {
  lastNearbyPeers = peers;
  const merged = new Map(peers.map((peer) => [peer.id, peer.name]));
  for (const [id, view] of nearbyViews) {
    if ((view.phase === "ready" || view.phase === "waiting") && !merged.has(id)) {
      merged.set(id, view.name);
    }
  }
  const rows = [...merged.entries()].sort((a, b) => a[1].localeCompare(b[1], "zh"));
  if (rows.length === 0) {
    nearbyListEl.innerHTML = `<li class="remote-empty">${escapeHtml(nearbyEmptyText())}</li>`;
    return;
  }
  nearbyListEl.innerHTML = rows
    .map(([id, name]) => {
      const view = nearbyViews.get(id);
      const note = view?.message
        ? `<p class="remote-peer-note">${escapeHtml(view.message)}</p>`
        : "";
      const projects = (view?.projects ?? [])
        .map(
          (project) =>
            `<p class="remote-peer-note">${escapeHtml(project.name)} · ${escapeHtml(project.path)}</p>`,
        )
        .join("");
      const button =
        !view || view.phase === "failed"
          ? `<button type="button" class="btn-primary btn-compact remote-peer-action" data-nearby-use="${escapeHtml(id)}">${escapeHtml(t("remote.nearbyUse"))}</button>`
          : "";
      return `
        <li class="remote-peer">
          <div class="remote-peer-body">
            <strong>${escapeHtml(name)}</strong>
            ${note}
            ${projects}
          </div>
          ${button}
        </li>
      `;
    })
    .join("");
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

async function loadNearbyProjects(id: string, name: string): Promise<void> {
  const view = nearbyViews.get(id);
  if (!view || view.phase !== "ready") return;
  try {
    const rows = await linkedListWorkspaces({ hostId: nearbyHostId(id) });
    const current = nearbyViews.get(id);
    if (!current || current.phase !== "ready") return;
    current.projects = rows.map((row) => ({
      name: row.title?.trim() || row.name,
      path: row.path,
    }));
    current.message =
      rows.length > 0
        ? t("remote.nearbyReady", { name })
        : t("remote.nearbyNoProjects", { name });
  } catch (error) {
    const current = nearbyViews.get(id);
    if (!current || current.phase !== "ready") return;
    current.message = withErrorDetail(t("remote.nearbyProjectsFailed", { name }), error);
  }
  renderNearby(lastNearbyPeers);
}

function paintNearbyShare(enabled: boolean): void {
  nearbyShareInputEl.checked = enabled;
  nearbyShareInputEl.setAttribute("aria-checked", enabled ? "true" : "false");
  nearbyShareEl.classList.toggle("is-on", enabled);
  nearbyShareLabelEl.textContent = t(enabled ? "remote.shareOpen" : "remote.shareClosed");
  nearbyShareHintEl.textContent = enabled ? t("remote.shareHint") : nearbyClosedHint();
}

type WanView = NearbyView;
const wanViews = new Map<string, WanView>();
const wanFails = new Map<string, number>();
const wanBusy = new Set<string>();
let lastWanComputers: Array<{ id: string; name: string; connected: boolean }> = [];

function accountHostId(id: string): string {
  return id.startsWith("acct-") ? id : `acct-${id}`;
}

function wanFailureMessage(kind: string): string {
  if (kind === "client") return t("remote.wanClient");
  if (kind === "lan") return t("remote.wanSameLan");
  if (kind === "off") return t("remote.wanUnavailable");
  if (kind === "ssh") return t("remote.wanFailed");
  return t("remote.wanFailed");
}

function renderWan(): void {
  if (lastWanComputers.length === 0) {
    wanListEl.innerHTML = `<li class="remote-empty">${escapeHtml(t("remote.wanEmpty"))}</li>`;
    return;
  }
  wanListEl.innerHTML = lastWanComputers
    .map((computer) => {
      const view = wanViews.get(computer.id);
      const note = view?.message
        ? `<p class="remote-peer-note">${escapeHtml(view.message)}</p>`
        : "";
      const projects = (view?.projects ?? [])
        .map(
          (project) =>
            `<p class="remote-peer-note">${escapeHtml(project.name)} · ${escapeHtml(project.path)}</p>`,
        )
        .join("");
      const retry = view?.phase === "failed";
      const button =
        !view || retry
          ? `<button type="button" class="btn-primary btn-compact remote-peer-action" data-wan-use="${escapeHtml(computer.id)}">${escapeHtml(t(retry ? "remote.wanRetry" : "remote.wanUse"))}</button>`
          : "";
      return `
        <li class="remote-peer">
          <div class="remote-peer-body">
            <strong>${escapeHtml(computer.name)}</strong>
            ${note}
            ${projects}
          </div>
          ${button}
        </li>
      `;
    })
    .join("");
}

function paintWanShare(status: AccountLinkStatus): void {
  wanShareInputEl.checked = status.sharing;
  wanShareInputEl.setAttribute("aria-checked", status.sharing ? "true" : "false");
  wanShareEl.classList.toggle("is-on", status.sharing);
  wanShareLabelEl.textContent = t(status.sharing ? "remote.wanOn" : "remote.wanOff");
  let hint = status.sharing
    ? status.publicIp
      ? t("remote.wanAddress", { ip: status.publicIp })
      : t("remote.wanAddressWait")
    : t("remote.wanHintOff");
  if (status.sharing && !status.keysReady) {
    hint = `${hint} ${t("remote.wanKeys")}`;
  }
  wanShareHintEl.textContent = hint;
  accountSignedIn = status.signedIn;
  paintNearbyShare(nearbyShareInputEl.checked);
  if (!status.signedIn) {
    wanListEl.innerHTML = `<li class="remote-empty">${escapeHtml(t("remote.wanNeedSignIn"))}</li>`;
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
      projects: [],
    });
    void loadWanProjects(computer.id, computer.name);
  }
  renderWan();
}

async function loadWanProjects(id: string, name: string): Promise<void> {
  const view = wanViews.get(id);
  if (!view || view.phase !== "ready") return;
  try {
    const rows = await linkedListWorkspaces({ hostId: accountHostId(id) });
    const current = wanViews.get(id);
    if (!current || current.phase !== "ready") return;
    current.projects = rows.map((row) => ({
      name: row.title?.trim() || row.name,
      path: row.path,
    }));
    current.message =
      rows.length > 0 ? t("remote.wanReady", { name }) : t("remote.wanNoProjects", { name });
  } catch {
    const current = wanViews.get(id);
    if (!current || current.phase !== "ready") return;
    current.message = t("remote.wanProjectsFailed", { name });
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
    projects: [],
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
        projects: [],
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
      projects: [],
    });
    renderWan();
    await loadWanProjects(id, connectedName);
  } catch {
    wanFails.set(id, (wanFails.get(id) ?? 0) + 1);
    wanViews.set(id, {
      phase: "failed",
      name,
      message: t("remote.wanFailed"),
      projects: [],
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
      projects: [],
    });
    changed = true;
    void loadNearbyProjects(id, name);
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
      nearbySelfNameEl.textContent = name;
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
    projects: [],
  });
  renderNearby(lastNearbyPeers);
  try {
    const report = await useNearbyComputer({ id });
    if (!report.ok) {
      const message = report.message.split(/\r?\n/).map((line) => line.trim()).find(Boolean) || t("remote.nearbyFailed");
      nearbyViews.set(id, { phase: "failed", name, message, projects: [] });
      renderNearby(lastNearbyPeers);
      return;
    }
    const connectedName = report.computerName || name;
    nearbyViews.set(id, {
      phase: "ready",
      name: connectedName,
      message: t("remote.nearbyReady", { name: connectedName }),
      projects: [],
    });
    renderNearby(lastNearbyPeers);
    await loadNearbyProjects(id, connectedName);
  } catch (error) {
    nearbyViews.set(id, {
      phase: "failed",
      name,
      message: withErrorDetail(t("remote.nearbyFailed"), error),
      projects: [],
    });
    renderNearby(lastNearbyPeers);
  } finally {
    remoteBusy = false;
  }
}

async function connectLinkedHostUi(hostId: string): Promise<void> {
  if (remoteBusy) return;
  remoteBusy = true;
  remoteHintEl.textContent = t("remote.connectClientRunning");
  try {
    const report = await connectLinkedHost({ id: hostId });
    remoteProbeStatus.set(hostId, report.ok ? "ok" : "fail");
    remoteProbeMessage.set(hostId, report.message);
    remoteHintEl.textContent = report.ok
      ? t("remote.connectClientOk", { name: report.computerName || hostId })
      : report.message || t("remote.connectClientFail");
    await loadRemoteProjects();
  } catch (error) {
    remoteHintEl.textContent = withErrorDetail(t("remote.connectClientFail"), error);
  } finally {
    remoteBusy = false;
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

function renderRemoteList(rows: RemoteProjectRow[]): void {
  if (rows.length === 0) {
    remoteListEl.hidden = true;
    remoteListEl.innerHTML = "";
    return;
  }

  remoteListEl.hidden = false;
  remoteListEl.innerHTML = rows
    .map((row) => {
      const target = `${row.host_id}/${row.project_id}`;
      return `
        <li class="ws-manage-item">
          <div class="ws-manage-main">
            <strong>${escapeHtml(target)}</strong>
            <span>${escapeHtml(row.path)}</span>
          </div>
          <div class="ws-manage-right">
            <div class="ws-manage-actions">
              <button type="button" class="btn-ghost btn-compact" data-remote-action="doctor" data-remote-target="${escapeHtml(target)}" ${remoteBusy ? "disabled" : ""}>${escapeHtml(t("remote.doctor"))}</button>
              <button type="button" class="btn-ghost btn-compact" data-remote-action="remove" data-remote-host="${escapeHtml(row.host_id)}" data-remote-project="${escapeHtml(row.project_id)}" ${remoteBusy ? "disabled" : ""}>${escapeHtml(t("remote.remove"))}</button>
            </div>
          </div>
        </li>
      `;
    })
    .join("");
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
    const [hostsDoc, hostRows, projects] = await Promise.all([
      listRemoteHosts(),
      listRemoteHostRows(),
      listRemoteProjects(),
    ]);
    const known = new Set(hostRows.map((row) => row.host_id));
    for (const id of [...remoteProbeStatus.keys()]) {
      if (!known.has(id)) {
        remoteProbeStatus.delete(id);
        remoteProbeMessage.delete(id);
      }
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
    wanShareHintEl.textContent = t(next ? "remote.wanAddressWait" : "remote.wanHintOff");
    void setWanShare({ enabled: next })
      .then(() => {
        if (epoch === wanShareEpoch) void refreshWan();
      })
      .catch(() => {
        if (epoch !== wanShareEpoch) return;
        wanShareInputEl.checked = !next;
        wanShareHintEl.textContent = t("remote.wanShareFailed");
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
        nearbyShareHintEl.textContent = t("remote.shareFailed");
      });
  });

  nearbyListEl.addEventListener("click", (event) => {
    const button = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-nearby-use]");
    if (!button?.dataset.nearbyUse) {
      return;
    }
    const name = button.closest("li")?.querySelector("strong")?.textContent?.trim() || "";
    void useNearbyComputerUi(button.dataset.nearbyUse, name);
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
  window.setInterval(() => {
    void refreshNearby();
    void refreshWan();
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
          remoteHintEl.textContent = t("remote.disconnectClient");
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
    },
  };
}
