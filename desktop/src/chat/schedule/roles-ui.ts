/** Assistant Roles tab: resident brain picker + unified scoped role roster (global routing + project helpers). */

import { paintLearned, refreshLearned } from "./learned-ui";
import {
  deleteProjectSubagent,
  listProjectSubagents,
  proactiveBrainConfigGet,
  proactiveBrainConfigSave,
  saveProjectSubagent,
  type BrainConfig,
  type DispatchTaskKind,
  type ProjectSubagent,
  type SpecialistSlot,
} from "../../ipc";
import { getLocale, t } from "../../i18n";
import { syncVoicePanelTabMode } from "./voice-workspace";
import { rememberSubagentNames } from "../format";
import {
  DEFAULT_BRAIN_RUNTIME,
  defaultBrainConfig,
  removeSpecialistSlot,
  taskKindLabel,
  upsertSpecialistSlot,
} from "../proactive/brain";
import { sessionWorkspaceName } from "../session-workspace";
import { ensureInstalledAgents, makeAgentBadge } from "./form";
import { runtimeDisplayLabel } from "./format";
import { scheduleState } from "./state";

const ALL_TASK_KINDS: DispatchTaskKind[] = [
  "general",
  "coding",
  "research",
  "computer",
  "ops",
];

let brainPickerGlobalBound = false;

interface RoleDraft {
  scope: "global" | "project";
  id: string;
  label: string;
  kinds: DispatchTaskKind[];
  runtime: string;
  fallbackRuntime: string;
  enabled: boolean;
  projectName: string;
  duty: string;
}

let roleDraft: RoleDraft = {
  scope: "global",
  id: "",
  label: "",
  kinds: ["coding"],
  runtime: DEFAULT_BRAIN_RUNTIME,
  fallbackRuntime: "",
  enabled: true,
  projectName: "",
  duty: "",
};

function availableProjectNames(): string[] {
  const names = new Set<string>();
  try {
    const doc = scheduleState.deps.workspaceDoc();
    if (doc?.workspaces) {
      for (const name of Object.keys(doc.workspaces)) {
        const clean = name.trim();
        if (clean) names.add(clean);
      }
    }
    const active = scheduleState.deps.activeSession();
    const cur = sessionWorkspaceName(active, doc) || "";
    if (cur.trim()) names.add(cur.trim());
  } catch {
    /* ignore */
  }
  return [...names].sort((a, b) => a.localeCompare(b));
}

function activeProjectName(): string {
  const all = availableProjectNames();
  if (scheduleState.selectedRoleProject && all.includes(scheduleState.selectedRoleProject)) {
    return scheduleState.selectedRoleProject;
  }
  try {
    const active = scheduleState.deps.activeSession();
    const doc = scheduleState.deps.workspaceDoc();
    const cur = sessionWorkspaceName(active, doc) || "";
    if (cur && all.includes(cur)) {
      scheduleState.selectedRoleProject = cur;
      return cur;
    }
  } catch {
    /* ignore */
  }
  const first = all[0] || "";
  if (first) scheduleState.selectedRoleProject = first;
  return first;
}

function closeAllBrainPickers(except?: HTMLElement | null): void {
  document.querySelectorAll<HTMLElement>(".chat-autonomy-picker-anchor").forEach((anchor) => {
    if (except && anchor === except) return;
    const trigger = anchor.querySelector<HTMLButtonElement>(".chat-autonomy-picker-trigger");
    const menu = anchor.querySelector<HTMLElement>(".chat-autonomy-picker-menu");
    if (menu) menu.hidden = true;
    trigger?.setAttribute("aria-expanded", "false");
  });
}

function ensureBrainPickerGlobalClose(): void {
  if (brainPickerGlobalBound) return;
  brainPickerGlobalBound = true;
  document.addEventListener("click", (event) => {
    const target = event.target as HTMLElement | null;
    if (target?.closest(".chat-autonomy-picker-anchor")) return;
    closeAllBrainPickers();
  });
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape") closeAllBrainPickers();
  });
}

function makeChevronSvg(): SVGSVGElement {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 12 12");
  svg.setAttribute("fill", "none");
  svg.setAttribute("aria-hidden", "true");
  svg.setAttribute("class", "chat-autonomy-picker-chevron");
  const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
  path.setAttribute("d", "M3 4.5L6 7.5L9 4.5");
  path.setAttribute("stroke", "currentColor");
  path.setAttribute("stroke-width", "1.4");
  path.setAttribute("stroke-linecap", "round");
  path.setAttribute("stroke-linejoin", "round");
  svg.append(path);
  return svg;
}

function makeCheckSvg(): SVGSVGElement {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 14 14");
  svg.setAttribute("fill", "none");
  svg.setAttribute("aria-hidden", "true");
  svg.setAttribute("class", "chat-autonomy-picker-check");
  const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
  path.setAttribute("d", "M3 7.3L5.6 9.9L11 4.2");
  path.setAttribute("stroke", "currentColor");
  path.setAttribute("stroke-width", "1.6");
  path.setAttribute("stroke-linecap", "round");
  path.setAttribute("stroke-linejoin", "round");
  svg.append(path);
  return svg;
}

export async function ensureBrainConfig(): Promise<BrainConfig> {
  await ensureInstalledAgents();
  if (scheduleState.brainConfigLoaded && scheduleState.brainConfig) {
    return scheduleState.brainConfig;
  }
  try {
    const loaded = await proactiveBrainConfigGet();
    scheduleState.brainConfig = loaded;
  } catch {
    scheduleState.brainConfig = scheduleState.brainConfig ?? defaultBrainConfig();
  }
  scheduleState.brainConfigLoaded = true;
  return scheduleState.brainConfig;
}

export async function ensureProjectSubagents(force = false): Promise<ProjectSubagent[]> {
  const project = activeProjectName();
  if (!project) {
    scheduleState.projectSubagents = [];
    scheduleState.projectSubagentsFor = "";
    return [];
  }
  if (!force && scheduleState.projectSubagentsFor === project) {
    return scheduleState.projectSubagents;
  }
  try {
    const list = await listProjectSubagents({ projectName: project });
    scheduleState.projectSubagents = list;
    scheduleState.projectSubagentsFor = project;
    rememberSubagentNames(list);
    return list;
  } catch {
    scheduleState.projectSubagents = [];
    scheduleState.projectSubagentsFor = project;
    return [];
  }
}

function availableBrainChoices(cfg: BrainConfig): Array<{ id: string; label: string }> {
  const seen = new Set<string>();
  const out: Array<{ id: string; label: string }> = [];
  const add = (id?: string | null, label?: string) => {
    const clean = (id || "").trim();
    if (!clean || seen.has(clean)) return;
    seen.add(clean);
    out.push({ id: clean, label: label?.trim() || runtimeDisplayLabel(clean) });
  };
  add(DEFAULT_BRAIN_RUNTIME, runtimeDisplayLabel(DEFAULT_BRAIN_RUNTIME));
  for (const agent of scheduleState.installedAgentsCache) {
    add(agent.id, agent.label);
  }
  add(cfg.brainRuntime);
  for (const slot of cfg.specialists) {
    add(slot.runtime);
    add(slot.fallbackRuntime);
  }
  return out;
}

async function persistBrainConfig(
  next: BrainConfig,
  successKey: Parameters<typeof t>[0] = "chat.autonomyBrainSaved",
): Promise<void> {
  scheduleState.brainConfig = next;
  scheduleState.brainConfigLoaded = true;
  paintRolesSection();
  try {
    const saved = await proactiveBrainConfigSave(next);
    scheduleState.brainConfig = saved;
    paintRolesSection();
    scheduleState.deps.setStatus(t(successKey), "ok");
  } catch {
    scheduleState.deps.setStatus(t("chat.autonomyBrainSaveFailed"), "warn");
  }
}

function mountAgentPicker(opts: {
  anchor: HTMLElement;
  ariaLabel: string;
  choices: Array<{ id: string; label: string }>;
  selectedId: string;
  allowFollowBrain?: boolean;
  isBrain?: boolean;
  fullWidth?: boolean;
  onPick: (runtimeId: string) => void;
}): void {
  ensureBrainPickerGlobalClose();
  opts.anchor.replaceChildren();

  const trigger = document.createElement("button");
  trigger.type = "button";
  const isEmpty = !opts.selectedId;
  const classes = ["chat-autonomy-picker-trigger"];
  if (opts.isBrain) {
    classes.push("is-brain");
  } else if (opts.fullWidth) {
    classes.push("is-full");
    if (isEmpty) classes.push("is-muted");
  } else {
    classes.push("is-compact", isEmpty ? "is-muted" : "is-assigned");
  }
  trigger.className = classes.join(" ");
  trigger.setAttribute("aria-haspopup", "listbox");
  trigger.setAttribute("aria-expanded", "false");
  trigger.setAttribute("aria-label", opts.ariaLabel);

  const valWrap = document.createElement("span");
  valWrap.className = "chat-autonomy-picker-value";
  if (isEmpty && opts.allowFollowBrain) {
    valWrap.textContent = t("chat.autonomySpecialistFollowBrain");
  } else {
    const picked = opts.choices.find((c) => c.id === opts.selectedId);
    const label = picked?.label || runtimeDisplayLabel(opts.selectedId);
    valWrap.append(makeAgentBadge(opts.selectedId, label));
    if (opts.isBrain && opts.selectedId === DEFAULT_BRAIN_RUNTIME) {
      const tag = document.createElement("span");
      tag.className = "chat-autonomy-brain-tag";
      tag.textContent = t("chat.autonomyBrainDefaultTag");
      valWrap.append(tag);
    }
  }
  trigger.append(valWrap, makeChevronSvg());

  const menu = document.createElement("div");
  menu.className = "chat-autonomy-picker-menu";
  menu.setAttribute("role", "listbox");
  menu.hidden = true;

  const appendOption = (id: string, label: string, muted = false) => {
    const item = document.createElement("button");
    item.type = "button";
    const selected = id === opts.selectedId;
    item.className = `chat-autonomy-picker-item${selected ? " is-selected" : ""}${muted ? " is-muted" : ""}`;
    item.setAttribute("role", "option");
    item.setAttribute("aria-selected", selected ? "true" : "false");

    const left = document.createElement("span");
    left.className = "chat-autonomy-picker-item-left";
    if (id) {
      left.append(makeAgentBadge(id, label));
      if (id === DEFAULT_BRAIN_RUNTIME) {
        const tag = document.createElement("span");
        tag.className = "chat-autonomy-brain-tag";
        tag.textContent = t("chat.autonomyBrainDefaultTag");
        left.append(tag);
      }
    } else {
      left.textContent = label;
    }
    item.append(left);
    if (selected) item.append(makeCheckSvg());

    item.addEventListener("click", (event) => {
      event.stopPropagation();
      closeAllBrainPickers();
      if (id !== opts.selectedId) opts.onPick(id);
    });
    menu.append(item);
  };

  if (opts.allowFollowBrain) {
    appendOption("", t("chat.autonomySpecialistFollowBrain"), true);
    const divider = document.createElement("div");
    divider.className = "chat-autonomy-picker-divider";
    menu.append(divider);
  }
  for (const choice of opts.choices) {
    appendOption(choice.id, choice.label);
  }

  trigger.addEventListener("click", (event) => {
    event.stopPropagation();
    const willOpen = menu.hidden;
    closeAllBrainPickers(opts.anchor);
    menu.hidden = !willOpen;
    trigger.setAttribute("aria-expanded", willOpen ? "true" : "false");
  });

  opts.anchor.append(trigger, menu);
}

function makeFolderSvg(): SVGSVGElement {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 16 16");
  svg.setAttribute("fill", "none");
  svg.setAttribute("aria-hidden", "true");
  svg.setAttribute("width", "13");
  svg.setAttribute("height", "13");
  const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
  path.setAttribute("d", "M2 4.5A1.5 1.5 0 0 1 3.5 3h2.6l1.3 1.5h5.1A1.5 1.5 0 0 1 14 6v5.5a1.5 1.5 0 0 1-1.5 1.5h-9A1.5 1.5 0 0 1 2 11.5v-7z");
  path.setAttribute("stroke", "currentColor");
  path.setAttribute("stroke-width", "1.25");
  path.setAttribute("stroke-linejoin", "round");
  svg.append(path);
  return svg;
}

function mountProjectPicker(opts: {
  anchor: HTMLElement;
  ariaLabel: string;
  projects: string[];
  selected: string;
  fullWidth?: boolean;
  disabled?: boolean;
  onPick: (projectName: string) => void;
}): void {
  ensureBrainPickerGlobalClose();
  opts.anchor.replaceChildren();

  const trigger = document.createElement("button");
  trigger.type = "button";
  const classes = ["chat-autonomy-picker-trigger"];
  if (opts.fullWidth) {
    classes.push("is-full");
  } else {
    classes.push("is-compact");
  }
  if (!opts.selected) classes.push("is-muted");
  trigger.className = classes.join(" ");
  trigger.disabled = Boolean(opts.disabled) || opts.projects.length === 0;
  trigger.setAttribute("aria-haspopup", "listbox");
  trigger.setAttribute("aria-expanded", "false");
  trigger.setAttribute("aria-label", opts.ariaLabel);

  const valWrap = document.createElement("span");
  valWrap.className = "chat-autonomy-picker-value";
  valWrap.append(makeFolderSvg());
  const labelSpan = document.createElement("span");
  labelSpan.textContent = opts.selected || t("chat.rolesGroupProjectNone");
  valWrap.append(labelSpan);
  trigger.append(valWrap, makeChevronSvg());

  const menu = document.createElement("div");
  menu.className = "chat-autonomy-picker-menu";
  menu.setAttribute("role", "listbox");
  menu.hidden = true;

  for (const name of opts.projects) {
    const item = document.createElement("button");
    item.type = "button";
    const selected = name === opts.selected;
    item.className = `chat-autonomy-picker-item${selected ? " is-selected" : ""}`;
    item.setAttribute("role", "option");
    item.setAttribute("aria-selected", selected ? "true" : "false");

    const left = document.createElement("span");
    left.className = "chat-autonomy-picker-item-left";
    left.append(makeFolderSvg());
    const text = document.createElement("span");
    text.textContent = name;
    left.append(text);
    item.append(left);
    if (selected) item.append(makeCheckSvg());

    item.addEventListener("click", (event) => {
      event.stopPropagation();
      closeAllBrainPickers();
      if (name !== opts.selected) opts.onPick(name);
    });
    menu.append(item);
  }

  trigger.addEventListener("click", (event) => {
    if (trigger.disabled) return;
    event.stopPropagation();
    const willOpen = menu.hidden;
    closeAllBrainPickers(opts.anchor);
    menu.hidden = !willOpen;
    trigger.setAttribute("aria-expanded", willOpen ? "true" : "false");
  });

  opts.anchor.append(trigger, menu);
}

function makeStarterRoles(cfg: BrainConfig, zh: boolean): SpecialistSlot[] {
  const installed = new Set(scheduleState.installedAgentsCache.map((a) => a.id));
  const pickPreferred = (...candidates: string[]) =>
    candidates.find((id) => installed.has(id)) || cfg.brainRuntime || DEFAULT_BRAIN_RUNTIME;

  return [
    {
      id: "role-coding",
      label: zh ? "写代码助手" : "Coding specialist",
      kinds: ["coding"],
      runtime: pickPreferred("claude-code", "codex", "cursor"),
      fallbackRuntime: null,
      enabled: true,
    },
    {
      id: "role-research",
      label: zh ? "资料调研" : "Research specialist",
      kinds: ["research"],
      runtime: pickPreferred("openclaw", "hermes", "doctor"),
      fallbackRuntime: null,
      enabled: true,
    },
    {
      id: "role-computer",
      label: zh ? "电脑操作员" : "Computer operator",
      kinds: ["computer"],
      runtime: pickPreferred("doctor", "claude-code"),
      fallbackRuntime: null,
      enabled: true,
    },
    {
      id: "role-ops",
      label: zh ? "诊断与维护" : "Diagnostics & ops",
      kinds: ["ops"],
      runtime: DEFAULT_BRAIN_RUNTIME,
      fallbackRuntime: null,
      enabled: true,
    },
  ];
}

export function openRoleEditor(slot?: SpecialistSlot | null, defaultScope: "global" | "project" = "global"): void {
  const cfg = scheduleState.brainConfig ?? defaultBrainConfig();
  const project = activeProjectName();
  if (slot) {
    scheduleState.editingRoleId = slot.id;
    scheduleState.editingRoleScope = "global";
    roleDraft = {
      scope: "global",
      id: slot.id,
      label: slot.label,
      kinds: slot.kinds.length > 0 ? [...slot.kinds] : ["general"],
      runtime: slot.runtime || cfg.brainRuntime || DEFAULT_BRAIN_RUNTIME,
      fallbackRuntime: slot.fallbackRuntime || "",
      enabled: slot.enabled,
      projectName: project,
      duty: "",
    };
  } else {
    scheduleState.editingRoleId = null;
    scheduleState.editingRoleScope = defaultScope;
    roleDraft = {
      scope: defaultScope,
      id: defaultScope === "global" ? `role-${Date.now().toString(36)}` : "",
      label: "",
      kinds: ["coding"],
      runtime: cfg.brainRuntime || DEFAULT_BRAIN_RUNTIME,
      fallbackRuntime: "",
      enabled: true,
      projectName: project,
      duty: "",
    };
  }
  scheduleState.roleEditorOpen = true;
  paintRolesSection();
  document.querySelector<HTMLInputElement>("#chat-roles-name-input")?.focus();
}

export function openProjectRoleEditor(subagent: ProjectSubagent): void {
  const cfg = scheduleState.brainConfig ?? defaultBrainConfig();
  scheduleState.editingRoleId = subagent.id;
  scheduleState.editingRoleScope = "project";
  roleDraft = {
    scope: "project",
    id: subagent.id,
    label: subagent.name,
    kinds: ["general"],
    runtime: cfg.brainRuntime || DEFAULT_BRAIN_RUNTIME,
    fallbackRuntime: "",
    enabled: true,
    projectName: activeProjectName(),
    duty: subagent.responsibility,
  };
  scheduleState.roleEditorOpen = true;
  paintRolesSection();
  document.querySelector<HTMLInputElement>("#chat-roles-name-input")?.focus();
}

export function closeRoleEditor(): void {
  scheduleState.roleEditorOpen = false;
  scheduleState.editingRoleId = null;
  paintRolesSection();
}

function paintRoleEditor(cfg: BrainConfig, choices: Array<{ id: string; label: string }>, zh: boolean): void {
  const editor = document.querySelector<HTMLElement>("#chat-roles-editor");
  if (!editor) return;
  editor.hidden = !scheduleState.roleEditorOpen;
  if (!scheduleState.roleEditorOpen) return;

  const projects = availableProjectNames();
  const project = activeProjectName();
  const isEditing = Boolean(scheduleState.editingRoleId);
  const titleEl = document.querySelector<HTMLElement>("#chat-roles-editor-title");
  if (titleEl) {
    titleEl.textContent = isEditing ? t("chat.rolesFormEditTitle") : t("chat.rolesFormNewTitle");
  }

  const projectScopeTitle = document.querySelector<HTMLElement>("#chat-roles-scope-project-title");
  if (projectScopeTitle) {
    projectScopeTitle.textContent = t("chat.rolesScopeProject");
  }

  document.querySelectorAll<HTMLButtonElement>("[data-role-scope]").forEach((btn) => {
    const scope = btn.dataset.roleScope as "global" | "project";
    const on = roleDraft.scope === scope;
    btn.classList.toggle("is-on", on);
    btn.setAttribute("aria-checked", on ? "true" : "false");
    btn.disabled = isEditing || (scope === "project" && projects.length === 0);
  });

  const nameInput = document.querySelector<HTMLInputElement>("#chat-roles-name-input");
  if (nameInput && document.activeElement !== nameInput) {
    nameInput.value = roleDraft.label;
  }

  const globalFields = document.querySelector<HTMLElement>("#chat-roles-global-fields");
  const projectFields = document.querySelector<HTMLElement>("#chat-roles-project-fields");
  if (globalFields) globalFields.hidden = roleDraft.scope !== "global";
  if (projectFields) projectFields.hidden = roleDraft.scope !== "project";

  if (roleDraft.scope === "project") {
    const editorProjectAnchor = document.querySelector<HTMLElement>("#chat-roles-editor-project-picker");
    if (editorProjectAnchor) {
      const selectedProj = roleDraft.projectName && projects.includes(roleDraft.projectName)
        ? roleDraft.projectName
        : project;
      roleDraft.projectName = selectedProj;
      mountProjectPicker({
        anchor: editorProjectAnchor,
        ariaLabel: t("chat.rolesFormProjectLabel"),
        projects,
        selected: selectedProj,
        fullWidth: true,
        disabled: isEditing,
        onPick: (picked) => {
          roleDraft.projectName = picked;
          paintRoleEditor(cfg, choices, zh);
        },
      });
    }
    const dutyInput = document.querySelector<HTMLTextAreaElement>("#chat-roles-duty-input");
    if (dutyInput && document.activeElement !== dutyInput) {
      dutyInput.value = roleDraft.duty;
    }
    return;
  }

  const kindsHost = document.querySelector<HTMLElement>("#chat-roles-kinds-chips");
  if (kindsHost) {
    kindsHost.replaceChildren();
    for (const kind of ALL_TASK_KINDS) {
      const btn = document.createElement("button");
      btn.type = "button";
      const on = roleDraft.kinds.includes(kind);
      btn.className = `chat-roles-kind-chip${on ? " is-on" : ""}`;
      btn.setAttribute("aria-pressed", on ? "true" : "false");
      btn.textContent = taskKindLabel(kind, zh);
      btn.addEventListener("click", () => {
        if (roleDraft.kinds.includes(kind)) {
          if (roleDraft.kinds.length > 1) {
            roleDraft.kinds = roleDraft.kinds.filter((k) => k !== kind);
          }
        } else {
          roleDraft.kinds = [...roleDraft.kinds, kind];
        }
        paintRoleEditor(cfg, choices, zh);
      });
      kindsHost.append(btn);
    }
  }

  const runtimeAnchor = document.querySelector<HTMLElement>("#chat-roles-runtime-picker");
  if (runtimeAnchor) {
    mountAgentPicker({
      anchor: runtimeAnchor,
      ariaLabel: t("chat.rolesFormRuntimeLabel"),
      choices,
      selectedId: roleDraft.runtime || cfg.brainRuntime || DEFAULT_BRAIN_RUNTIME,
      fullWidth: true,
      onPick: (picked) => {
        roleDraft.runtime = picked;
        paintRoleEditor(cfg, choices, zh);
      },
    });
  }

  const fallbackAnchor = document.querySelector<HTMLElement>("#chat-roles-fallback-picker");
  if (fallbackAnchor) {
    mountAgentPicker({
      anchor: fallbackAnchor,
      ariaLabel: t("chat.rolesFormFallbackLabel"),
      choices,
      selectedId: roleDraft.fallbackRuntime,
      allowFollowBrain: true,
      fullWidth: true,
      onPick: (picked) => {
        roleDraft.fallbackRuntime = picked;
        paintRoleEditor(cfg, choices, zh);
      },
    });
  }
}

export function paintRolesSection(): void {
  const brainPickerHost = document.querySelector<HTMLElement>("#chat-autonomy-brain-picker");
  const listHost = document.querySelector<HTMLElement>("#chat-roles-list");
  const emptyEl = document.querySelector<HTMLElement>("#chat-roles-empty");
  const projectListHost = document.querySelector<HTMLElement>("#chat-project-roles-list");
  const projectEmptyEl = document.querySelector<HTMLElement>("#chat-project-roles-empty");
  const projectEmptyText = document.querySelector<HTMLElement>("#chat-project-roles-empty-text");
  const countBadge = document.querySelector<HTMLElement>("#chat-roles-count-badge");
  const seedBtn = document.querySelector<HTMLButtonElement>("#chat-roles-seed-btn");
  if (!brainPickerHost && !listHost) return;

  const zh = getLocale() !== "en";
  const cfg = scheduleState.brainConfig ?? defaultBrainConfig();
  const activeBrain = cfg.brainRuntime.trim() || DEFAULT_BRAIN_RUNTIME;
  const choices = availableBrainChoices(cfg);
  const project = activeProjectName();
  const projectItems = project && scheduleState.projectSubagentsFor === project
    ? scheduleState.projectSubagents
    : [];

  if (brainPickerHost) {
    mountAgentPicker({
      anchor: brainPickerHost,
      ariaLabel: t("chat.autonomyBrainTitle"),
      choices,
      selectedId: activeBrain,
      isBrain: true,
      onPick: (picked) => {
        void persistBrainConfig({ ...cfg, brainRuntime: picked });
      },
    });
  }

  paintRoleEditor(cfg, choices, zh);

  const globalCount = cfg.specialists.length;
  const totalCount = globalCount + projectItems.length;
  if (countBadge) {
    countBadge.hidden = totalCount === 0;
    countBadge.textContent = t("chat.rolesCountBadge", { count: String(totalCount) });
  }
  const subtabCount = document.querySelector<HTMLElement>("#chat-roles-subtab-count");
  if (subtabCount) {
    subtabCount.hidden = totalCount === 0;
    subtabCount.textContent = String(totalCount);
  }
  if (seedBtn) {
    seedBtn.hidden = globalCount > 0;
  }

  // Group 1: Global routing roles
  if (listHost) {
    listHost.replaceChildren();
    listHost.hidden = globalCount === 0;
    if (emptyEl) emptyEl.hidden = globalCount > 0;

    for (const slot of cfg.specialists) {
      const card = document.createElement("article");
      card.className = `chat-role-card${slot.enabled ? "" : " is-paused"}`;

      const head = document.createElement("div");
      head.className = "chat-role-card-head";

      const title = document.createElement("strong");
      title.className = "chat-role-card-title";
      title.textContent = slot.label || runtimeDisplayLabel(slot.runtime);

      const sw = document.createElement("button");
      sw.type = "button";
      sw.className = "chat-autonomy-switch is-sm";
      sw.setAttribute("role", "switch");
      sw.setAttribute("aria-checked", slot.enabled ? "true" : "false");
      sw.title = slot.enabled ? t("chat.rolesEnabled") : t("chat.rolesPaused");
      const thumb = document.createElement("span");
      thumb.className = "chat-autonomy-switch-thumb";
      thumb.setAttribute("aria-hidden", "true");
      sw.append(thumb);
      sw.addEventListener("click", () => {
        const next = upsertSpecialistSlot(cfg, { ...slot, enabled: !slot.enabled });
        void persistBrainConfig(next, "chat.rolesSaved");
      });

      head.append(title, sw);

      const kindsRow = document.createElement("div");
      kindsRow.className = "chat-role-card-kinds";
      for (const kind of slot.kinds) {
        const pill = document.createElement("span");
        pill.className = "chat-role-kind-pill";
        pill.textContent = taskKindLabel(kind, zh);
        kindsRow.append(pill);
      }

      const agentRow = document.createElement("div");
      agentRow.className = "chat-role-card-agent";
      const primary = choices.find((c) => c.id === slot.runtime);
      agentRow.append(
        makeAgentBadge(slot.runtime, primary?.label || runtimeDisplayLabel(slot.runtime)),
      );
      if (slot.fallbackRuntime) {
        const fb = document.createElement("span");
        fb.className = "chat-role-card-fallback";
        fb.textContent = `${t("chat.rolesFallbackLabel")}: ${runtimeDisplayLabel(slot.fallbackRuntime)}`;
        agentRow.append(fb);
      }

      const foot = document.createElement("div");
      foot.className = "chat-role-card-foot";

      const editBtn = document.createElement("button");
      editBtn.type = "button";
      editBtn.className = "chat-role-action-btn";
      editBtn.textContent = t("chat.rolesEdit");
      editBtn.addEventListener("click", () => openRoleEditor(slot));

      const delBtn = document.createElement("button");
      delBtn.type = "button";
      delBtn.className = "chat-role-action-btn is-danger";
      delBtn.textContent = t("chat.rolesDelete");
      delBtn.addEventListener("click", () => {
        if (scheduleState.editingRoleScope === "global" && scheduleState.editingRoleId === slot.id) {
          scheduleState.roleEditorOpen = false;
          scheduleState.editingRoleId = null;
        }
        const next = removeSpecialistSlot(cfg, slot.id);
        void persistBrainConfig(next, "chat.rolesDeleted");
      });

      foot.append(editBtn, delBtn);
      card.append(head, kindsRow, agentRow, foot);
      listHost.append(card);
    }
  }

  // Group 2: Current project subagent helpers
  const projectPickerHost = document.querySelector<HTMLElement>("#chat-roles-project-picker");
  if (projectPickerHost) {
    mountProjectPicker({
      anchor: projectPickerHost,
      ariaLabel: t("chat.rolesPickProject"),
      projects: availableProjectNames(),
      selected: project,
      onPick: (picked) => {
        scheduleState.selectedRoleProject = picked;
        void ensureProjectSubagents(true).then(() => paintRolesSection());
      },
    });
  }
  if (projectListHost) {
    projectListHost.replaceChildren();
    projectListHost.hidden = projectItems.length === 0;
    if (projectEmptyEl) {
      projectEmptyEl.hidden = projectItems.length > 0;
    }
    if (projectEmptyText) {
      projectEmptyText.textContent = project
        ? t("chat.rolesProjectEmpty")
        : t("chat.rolesProjectNeedPick");
    }

    for (const sub of projectItems) {
      const card = document.createElement("article");
      card.className = "chat-role-card";

      const head = document.createElement("div");
      head.className = "chat-role-card-head";

      const title = document.createElement("strong");
      title.className = "chat-role-card-title";
      title.textContent = sub.name;

      const tag = document.createElement("span");
      tag.className = "chat-role-kind-pill";
      tag.textContent = t("chat.rolesProjectBadgeOnly");

      head.append(title, tag);

      const duty = document.createElement("p");
      duty.className = "chat-role-card-duty";
      duty.textContent = sub.responsibility;

      const foot = document.createElement("div");
      foot.className = "chat-role-card-foot";

      const editBtn = document.createElement("button");
      editBtn.type = "button";
      editBtn.className = "chat-role-action-btn";
      editBtn.textContent = t("chat.rolesEdit");
      editBtn.addEventListener("click", () => openProjectRoleEditor(sub));

      const delBtn = document.createElement("button");
      delBtn.type = "button";
      delBtn.className = "chat-role-action-btn is-danger";
      delBtn.textContent = t("chat.rolesDelete");
      delBtn.addEventListener("click", () => {
        if (!project) return;
        void deleteProjectSubagent({ projectName: project, id: sub.id })
          .then(async () => {
            if (scheduleState.editingRoleScope === "project" && scheduleState.editingRoleId === sub.id) {
              scheduleState.roleEditorOpen = false;
              scheduleState.editingRoleId = null;
            }
            await ensureProjectSubagents(true);
            paintRolesSection();
            scheduleState.deps.setStatus(t("chat.rolesDeleted"), "ok");
          })
          .catch(() => {
            scheduleState.deps.setStatus(t("chat.subagentWriteFailed"), "warn");
          });
      });

      foot.append(editBtn, delBtn);
      card.append(head, duty, foot);
      projectListHost.append(card);
    }
  }
}

export function applyRolesSubTab(sub: "brain" | "specialists" | "learned"): void {
  scheduleState.rolesSubTab = sub;
  document.querySelectorAll<HTMLButtonElement>("[data-roles-subtab]").forEach((btn) => {
    const on = btn.dataset.rolesSubtab === sub;
    btn.classList.toggle("is-on", on);
    btn.setAttribute("aria-selected", on ? "true" : "false");
  });
  const brainCard = document.querySelector<HTMLElement>("#chat-autonomy-brain-section");
  const rolesSection = document.querySelector<HTMLElement>("#chat-roles-section");
  if (brainCard) brainCard.hidden = sub !== "brain";
  if (rolesSection) rolesSection.hidden = sub !== "specialists";
  const learnedSection = document.querySelector<HTMLElement>("#chat-learned-section");
  if (learnedSection) learnedSection.hidden = sub !== "learned";
  const headAddBtn = document.querySelector<HTMLElement>("#chat-roles-head-add");
  if (headAddBtn) headAddBtn.hidden = scheduleState.assistantTab !== "roles" || sub === "learned";
  paintLearned();
}

export function applyAssistantTab(tab: "live" | "tasks" | "roles"): void {
  const liveTabBtn = document.querySelector<HTMLButtonElement>('[data-assistant-tab="live"]');
  const effectiveTab = tab === "live" && liveTabBtn?.hidden ? "tasks" : tab;
  scheduleState.assistantTab = effectiveTab;
  const isLive = effectiveTab === "live";
  const isTasks = effectiveTab === "tasks";
  const isRoles = effectiveTab === "roles";

  document.querySelectorAll<HTMLButtonElement>("[data-assistant-tab]").forEach((btn) => {
    const on = btn.dataset.assistantTab === effectiveTab;
    btn.classList.toggle("is-on", on);
    btn.setAttribute("aria-selected", on ? "true" : "false");
  });

  const livePane = document.querySelector<HTMLElement>("#chat-assistant-live-pane");
  const tasksPane = document.querySelector<HTMLElement>("#chat-assistant-tasks-pane");
  const rolesPane = document.querySelector<HTMLElement>("#chat-assistant-roles-pane");
  const autonomyCard = document.querySelector<HTMLElement>("#chat-autonomy-card");
  const scanNowBtn = document.querySelector<HTMLElement>("#chat-autonomy-scan-now");
  const guardEl = document.querySelector<HTMLElement>("#chat-schedules-guard");
  const viewToggle = document.querySelector<HTMLElement>("#chat-schedule-view-toggle");
  const refreshBtn = document.querySelector<HTMLElement>("#chat-schedules-refresh");
  const newScheduleBtn = document.querySelector<HTMLElement>("#chat-schedules-new");
  const headAddRoleBtn = document.querySelector<HTMLElement>("#chat-roles-head-add");

  if (livePane) livePane.hidden = !isLive;
  if (tasksPane) tasksPane.hidden = !isTasks;
  if (rolesPane) rolesPane.hidden = !isRoles;
  if (autonomyCard) autonomyCard.hidden = isLive;
  if (scanNowBtn) scanNowBtn.hidden = !isTasks;
  if (guardEl && !isTasks) guardEl.hidden = true;
  if (viewToggle) viewToggle.hidden = true;
  if (refreshBtn) refreshBtn.hidden = !isTasks;
  if (newScheduleBtn) {
    const formOpen = Boolean(document.querySelector<HTMLElement>("#chat-schedule-form") && !document.querySelector<HTMLElement>("#chat-schedule-form")?.hidden);
    newScheduleBtn.hidden = !isTasks || formOpen || scheduleState.channelSignedIn === false;
  }
  if (headAddRoleBtn) headAddRoleBtn.hidden = !isRoles;

  const pageTitle = document.querySelector<HTMLElement>("#chat-schedule-page-title");
  if (pageTitle) {
    pageTitle.textContent = isLive
      ? t("chat.assistantTabLive")
      : isRoles
        ? t("chat.assistantTabRoles")
        : t("chat.assistantTabTasks");
  }

  if (isRoles) {
    applyRolesSubTab(scheduleState.rolesSubTab);
    paintRolesSection();
    void refreshLearned();
    void Promise.all([ensureBrainConfig(), ensureProjectSubagents()]).then(() => paintRolesSection());
  }
  syncVoicePanelTabMode();
}

export function bindRolesControls(): void {
  const onAssistantTabClick = (event: Event) => {
    const btn = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-assistant-tab]");
    const next = btn?.dataset.assistantTab;
    if (next === "live" || next === "tasks" || next === "roles") {
      applyAssistantTab(next);
    }
  };
  document.querySelector<HTMLElement>("#chat-assistant-tabs")?.addEventListener("click", onAssistantTabClick);
  document.querySelector<HTMLElement>("#chat-assistant-side-nav")?.addEventListener("click", onAssistantTabClick);

  document.querySelector<HTMLElement>("#chat-roles-subtabs")?.addEventListener("click", (event) => {
    const btn = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-roles-subtab]");
    const next = btn?.dataset.rolesSubtab;
    if (next === "brain" || next === "specialists" || next === "learned") {
      applyRolesSubTab(next);
    }
  });

  document.querySelector<HTMLElement>("#chat-roles-scope-toggle")?.addEventListener("click", (event) => {
    const btn = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-role-scope]");
    if (!btn || btn.disabled) return;
    const scope = btn.dataset.roleScope;
    if (scope !== "global" && scope !== "project") return;
    roleDraft.scope = scope;
    paintRolesSection();
  });

  const handleOpenNew = () => {
    if (scheduleState.assistantTab !== "roles") {
      applyAssistantTab("roles");
    }
    if (scheduleState.rolesSubTab !== "specialists") {
      applyRolesSubTab("specialists");
    }
    openRoleEditor(null, "global");
  };
  document.querySelector<HTMLButtonElement>("#chat-roles-add-btn")?.addEventListener("click", handleOpenNew);
  document.querySelector<HTMLButtonElement>("#chat-roles-head-add")?.addEventListener("click", handleOpenNew);

  document.querySelector<HTMLButtonElement>("#chat-roles-seed-btn")?.addEventListener("click", () => {
    const zh = getLocale() !== "en";
    const cfg = scheduleState.brainConfig ?? defaultBrainConfig();
    const starters = makeStarterRoles(cfg, zh);
    void persistBrainConfig({ ...cfg, specialists: starters }, "chat.rolesStarterLoaded");
  });

  document.querySelector<HTMLButtonElement>("#chat-roles-cancel-btn")?.addEventListener("click", () => {
    closeRoleEditor();
  });

  const nameInput = document.querySelector<HTMLInputElement>("#chat-roles-name-input");
  nameInput?.addEventListener("input", () => {
    roleDraft.label = nameInput.value;
  });

  const dutyInput = document.querySelector<HTMLTextAreaElement>("#chat-roles-duty-input");
  dutyInput?.addEventListener("input", () => {
    roleDraft.duty = dutyInput.value;
  });

  const submitRole = () => {
    const cleanName = (nameInput?.value ?? roleDraft.label).trim();
    if (!cleanName) {
      scheduleState.deps.setStatus(t("chat.rolesFormNameRequired"), "warn");
      nameInput?.focus();
      return;
    }

    if (roleDraft.scope === "project") {
      const project = roleDraft.projectName.trim() || activeProjectName();
      if (!project) {
        scheduleState.deps.setStatus(t("chat.subagentNeedProject"), "warn");
        return;
      }
      const cleanDuty = (dutyInput?.value ?? roleDraft.duty).trim();
      if (!cleanDuty) {
        scheduleState.deps.setStatus(t("chat.rolesFormDutyRequired"), "warn");
        dutyInput?.focus();
        return;
      }
      void saveProjectSubagent({
        projectName: project,
        id: scheduleState.editingRoleScope === "project" && scheduleState.editingRoleId
          ? scheduleState.editingRoleId
          : undefined,
        name: cleanName,
        responsibility: cleanDuty,
      })
        .then(async () => {
          scheduleState.selectedRoleProject = project;
          scheduleState.roleEditorOpen = false;
          scheduleState.editingRoleId = null;
          await ensureProjectSubagents(true);
          paintRolesSection();
          scheduleState.deps.setStatus(t("chat.subagentSaved"), "ok");
        })
        .catch(() => {
          scheduleState.deps.setStatus(t("chat.subagentWriteFailed"), "warn");
        });
      return;
    }

    const cfg = scheduleState.brainConfig ?? defaultBrainConfig();
    const slot: SpecialistSlot = {
      id: roleDraft.id || `role-${Date.now().toString(36)}`,
      label: cleanName,
      kinds: roleDraft.kinds.length > 0 ? [...roleDraft.kinds] : ["general"],
      runtime: roleDraft.runtime || cfg.brainRuntime || DEFAULT_BRAIN_RUNTIME,
      fallbackRuntime: roleDraft.fallbackRuntime.trim() || null,
      enabled: roleDraft.enabled,
    };
    const next = upsertSpecialistSlot(cfg, slot);
    scheduleState.roleEditorOpen = false;
    scheduleState.editingRoleId = null;
    void persistBrainConfig(next, "chat.rolesSaved");
  };

  document.querySelector<HTMLButtonElement>("#chat-roles-save-btn")?.addEventListener("click", submitRole);
  nameInput?.addEventListener("keydown", (event) => {
    if (event.key === "Enter") {
      event.preventDefault();
      submitRole();
    }
  });
}
