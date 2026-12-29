/** Assistant Roles tab: resident brain picker + customizable specialist role cards. */

import {
  proactiveBrainConfigGet,
  proactiveBrainConfigSave,
  type BrainConfig,
  type DispatchTaskKind,
  type SpecialistSlot,
} from "../../ipc";
import { getLocale, t } from "../../i18n";
import {
  DEFAULT_BRAIN_RUNTIME,
  defaultBrainConfig,
  removeSpecialistSlot,
  taskKindLabel,
  upsertSpecialistSlot,
} from "../proactive/brain";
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
  id: string;
  label: string;
  kinds: DispatchTaskKind[];
  runtime: string;
  fallbackRuntime: string;
  enabled: boolean;
}

let roleDraft: RoleDraft = {
  id: "",
  label: "",
  kinds: ["coding"],
  runtime: DEFAULT_BRAIN_RUNTIME,
  fallbackRuntime: "",
  enabled: true,
};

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

export function openRoleEditor(slot?: SpecialistSlot | null): void {
  const cfg = scheduleState.brainConfig ?? defaultBrainConfig();
  if (slot) {
    scheduleState.editingRoleId = slot.id;
    roleDraft = {
      id: slot.id,
      label: slot.label,
      kinds: slot.kinds.length > 0 ? [...slot.kinds] : ["general"],
      runtime: slot.runtime || cfg.brainRuntime || DEFAULT_BRAIN_RUNTIME,
      fallbackRuntime: slot.fallbackRuntime || "",
      enabled: slot.enabled,
    };
  } else {
    scheduleState.editingRoleId = null;
    roleDraft = {
      id: `role-${Date.now().toString(36)}`,
      label: "",
      kinds: ["coding"],
      runtime: cfg.brainRuntime || DEFAULT_BRAIN_RUNTIME,
      fallbackRuntime: "",
      enabled: true,
    };
  }
  scheduleState.roleEditorOpen = true;
  paintRolesSection();
  const input = document.querySelector<HTMLInputElement>("#chat-roles-name-input");
  input?.focus();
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

  const titleEl = document.querySelector<HTMLElement>("#chat-roles-editor-title");
  if (titleEl) {
    titleEl.textContent = scheduleState.editingRoleId
      ? t("chat.rolesFormEditTitle")
      : t("chat.rolesFormNewTitle");
  }

  const nameInput = document.querySelector<HTMLInputElement>("#chat-roles-name-input");
  if (nameInput && document.activeElement !== nameInput) {
    nameInput.value = roleDraft.label;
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
  const countBadge = document.querySelector<HTMLElement>("#chat-roles-count-badge");
  const seedBtn = document.querySelector<HTMLButtonElement>("#chat-roles-seed-btn");
  if (!brainPickerHost && !listHost) return;

  const zh = getLocale() !== "en";
  const cfg = scheduleState.brainConfig ?? defaultBrainConfig();
  const activeBrain = cfg.brainRuntime.trim() || DEFAULT_BRAIN_RUNTIME;
  const choices = availableBrainChoices(cfg);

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

  const count = cfg.specialists.length;
  if (countBadge) {
    countBadge.hidden = count === 0;
    countBadge.textContent = t("chat.rolesCountBadge", { count: String(count) });
  }
  const subtabCount = document.querySelector<HTMLElement>("#chat-roles-subtab-count");
  if (subtabCount) {
    subtabCount.hidden = count === 0;
    subtabCount.textContent = String(count);
  }
  if (seedBtn) {
    seedBtn.hidden = count > 0;
  }

  if (listHost) {
    listHost.replaceChildren();
    listHost.hidden = count === 0;
    if (emptyEl) emptyEl.hidden = count > 0;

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
        if (scheduleState.editingRoleId === slot.id) {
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
}

export function applyRolesSubTab(sub: "brain" | "specialists"): void {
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
}

export function applyAssistantTab(tab: "tasks" | "roles"): void {
  scheduleState.assistantTab = tab;
  const isRoles = tab === "roles";

  document.querySelectorAll<HTMLButtonElement>("[data-assistant-tab]").forEach((btn) => {
    const on = btn.dataset.assistantTab === tab;
    btn.classList.toggle("is-on", on);
    btn.setAttribute("aria-selected", on ? "true" : "false");
  });

  const tasksPane = document.querySelector<HTMLElement>("#chat-assistant-tasks-pane");
  const rolesPane = document.querySelector<HTMLElement>("#chat-assistant-roles-pane");
  const guardEl = document.querySelector<HTMLElement>("#chat-schedules-guard");
  const viewToggle = document.querySelector<HTMLElement>("#chat-schedule-view-toggle");
  const refreshBtn = document.querySelector<HTMLElement>("#chat-schedules-refresh");
  const newScheduleBtn = document.querySelector<HTMLElement>("#chat-schedules-new");
  const headAddRoleBtn = document.querySelector<HTMLElement>("#chat-roles-head-add");
  const configBtn = document.querySelector<HTMLElement>("#chat-autonomy-config-btn");

  if (tasksPane) tasksPane.hidden = isRoles;
  if (rolesPane) rolesPane.hidden = !isRoles;
  if (guardEl && isRoles) guardEl.hidden = true;
  if (viewToggle) viewToggle.hidden = isRoles;
  if (refreshBtn) refreshBtn.hidden = isRoles;
  if (newScheduleBtn && isRoles) newScheduleBtn.hidden = true;
  if (headAddRoleBtn) headAddRoleBtn.hidden = !isRoles;
  if (configBtn) configBtn.hidden = isRoles;

  if (isRoles) {
    applyRolesSubTab(scheduleState.rolesSubTab);
    paintRolesSection();
    void ensureBrainConfig().then(() => paintRolesSection());
  }
}

export function bindRolesControls(): void {
  document.querySelector<HTMLElement>("#chat-assistant-tabs")?.addEventListener("click", (event) => {
    const btn = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-assistant-tab]");
    const next = btn?.dataset.assistantTab;
    if (next === "tasks" || next === "roles") {
      applyAssistantTab(next);
    }
  });

  document.querySelector<HTMLElement>("#chat-roles-subtabs")?.addEventListener("click", (event) => {
    const btn = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-roles-subtab]");
    const next = btn?.dataset.rolesSubtab;
    if (next === "brain" || next === "specialists") {
      applyRolesSubTab(next);
    }
  });

  const handleOpenNew = () => {
    if (scheduleState.assistantTab !== "roles") {
      applyAssistantTab("roles");
    }
    if (scheduleState.rolesSubTab !== "specialists") {
      applyRolesSubTab("specialists");
    }
    openRoleEditor(null);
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

  const submitRole = () => {
    const cleanName = (nameInput?.value ?? roleDraft.label).trim();
    if (!cleanName) {
      scheduleState.deps.setStatus(t("chat.rolesFormNameRequired"), "warn");
      nameInput?.focus();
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
