/** Create / edit form, time picker, and scene fill-in. */

import { setAgentBrandIcon } from "../../agent-brand";
import { projectDisplayLabel, sessionWorkspaceName } from "../session-workspace";
import {
  listInstalledAskAgents,
  polishSchedulePrompt,
  proactiveDispatchPreview,
  teamupsCreateSchedule,
  teamupsUpdateSchedule,
  type TeamupsSchedule,
} from "../../ipc";
import {
  buildDispatchRequest,
  recordSessionDispatch,
  resolveSpecialistLabel,
} from "../proactive/dispatch-ledger";
import { getLocale, t } from "../../i18n";
import {
  alignOnceHhmmToServer,
  CLOCK_SKEW_THRESHOLD_MS,
} from "./clock";
import {
  scheduleScenePreset,
  type ScheduleScene,
  type ScheduleScenePreset,
} from "./prompts";
import {
  getScheduleBinding,
  saveScheduleBinding,
} from "../proactive/schedule-bindings";
import {
  guardEl,
  formEl,
  formTitleEl,
  polishBtnEl,
  polishLabelEl,
  polishUndoEl,
  promptEl,
  freqEl,
  timeEl,
  timeBtnEl,
  timeLabelEl,
  timePopoverEl,
  timePresetsEl,
  timeHoursEl,
  timeMinutesEl,
  timeCustomEl,
  daysEl,
  clientEl,
  saveEl,
  projectSelectEl,
  runtimeInputEl,
  runtimeChipsEl,
} from "./dom";
import { scheduleState, SELF_PLACEHOLDER, TIME_PRESETS } from "./state";
import { closeScheduleDrawer, selectSessionCard } from "./board";
import { buildScheduleClientOptions, friendlyScheduleError, normalizeScheduleHhmm, runtimeDisplayLabel, weekdayLabel } from "./format";
import { effectiveSelectedClientId, ensureOwnClientInfo, findScheduleSession, loadSchedules, paintGuard, paintSchedules } from "./manage";

export function paintDays(): void {
  const box = daysEl();
  if (!box) return;
  box.replaceChildren();
  for (let isoDay = 1; isoDay <= 7; isoDay += 1) {
    const button = document.createElement("button");
    button.type = "button";
    button.className = scheduleState.pickedDays.has(isoDay)
      ? "chat-schedules-day is-on"
      : "chat-schedules-day";
    button.textContent = weekdayLabel(isoDay);
    button.addEventListener("click", () => {
      if (scheduleState.pickedDays.has(isoDay)) scheduleState.pickedDays.delete(isoDay);
      else scheduleState.pickedDays.add(isoDay);
      paintDays();
    });
    box.append(button);
  }
}


export function paintPoolField(): void {
  const field = document.querySelector<HTMLElement>("#chat-schedules-pool-field");
  const box = document.querySelector<HTMLInputElement>("#chat-schedules-pool");
  const hasNodes = scheduleState.computersCache.some((item) => item.node);
  const show = hasNodes && scheduleState.formMode !== "oneshot";
  if (field) field.hidden = !show;
  if (scheduleState.formMode === "oneshot") scheduleState.poolMode = false;
  if (box) box.checked = scheduleState.poolMode;
}

export function paintClientSelect(): void {
  const select = clientEl();
  if (!select) return;
  select.replaceChildren();

  paintPoolField();
  const { options, selected } = buildScheduleClientOptions({
    ownClientId: scheduleState.ownClientId,
    ownComputerName: scheduleState.ownComputerName,
    computers: scheduleState.computersCache,
    editingSchedule: scheduleState.editingSchedule,
    pickedClientId: scheduleState.pickedClientId,
    poolMode: scheduleState.poolMode,
  });

  for (const item of options) {
    const opt = document.createElement("option");
    opt.value = item.value;
    opt.textContent = item.label;
    select.append(opt);
  }
  select.value = selected;
}

export function resizePromptTextarea(): void {
  const prompt = promptEl();
  if (!prompt) return;
  prompt.style.height = "auto";
  const next = Math.min(Math.max(prompt.scrollHeight, 76), 200);
  prompt.style.height = `${next}px`;
}


export function currentHhmm(): string {
  return normalizeScheduleHhmm(timeEl()?.value || "") || "08:00";
}

export function syncOnceQuickPills(show: boolean): void {
  const host = document.querySelector<HTMLElement>("#chat-schedules-once-quick");
  if (!host) return;
  if (!show) {
    host.hidden = true;
    host.replaceChildren();
    return;
  }
  const zh = getLocale() !== "en";
  host.hidden = false;
  host.replaceChildren();
  const options = [
    { mins: 5, label: zh ? "5 分钟后" : "In 5m" },
    { mins: 30, label: zh ? "30 分钟后" : "In 30m" },
    { mins: 60, label: zh ? "1 小时后" : "In 1h" },
  ];
  for (const opt of options) {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "chat-schedules-once-pill";
    btn.textContent = opt.label;
    btn.addEventListener("click", () => {
      const target = new Date(Date.now() + opt.mins * 60_000);
      const hh = String(target.getHours()).padStart(2, "0");
      const mm = String(target.getMinutes()).padStart(2, "0");
      setScheduleTime(`${hh}:${mm}`);
    });
    host.append(btn);
  }
}

export function syncOnceTimeHint(): void {
  const hint = document.querySelector<HTMLElement>("#chat-schedules-time-hint");
  const freq = freqEl()?.value || "daily";
  const showOnce = freq === "once" && scheduleState.formMode === "schedule";
  syncOnceQuickPills(showOnce);
  if (!hint) return;
  if (!showOnce) {
    hint.hidden = true;
    hint.textContent = "";
    return;
  }
  if (Math.abs(scheduleState.serverClockOffsetMs) >= CLOCK_SKEW_THRESHOLD_MS) {
    const mins = Math.max(1, Math.round(Math.abs(scheduleState.serverClockOffsetMs) / 60_000));
    hint.hidden = false;
    hint.textContent = t("chat.schedulesClockSkewHint", { mins: String(mins) });
    return;
  }
  const [h, m] = currentHhmm().split(":").map(Number);
  if (!Number.isFinite(h) || !Number.isFinite(m)) {
    hint.hidden = true;
    return;
  }
  const now = new Date();
  const target = new Date(now.getFullYear(), now.getMonth(), now.getDate(), h, m, 0, 0);
  const diffMin = (target.getTime() - now.getTime()) / 60_000;
  const soon = diffMin >= -5 && diffMin <= 5;
  hint.hidden = !soon;
  hint.textContent = soon ? t("chat.schedulesOnceSoonHint") : "";
}

export function setScheduleTime(raw: string): void {
  const hhmm = normalizeScheduleHhmm(raw) || "08:00";
  const input = timeEl();
  if (input) input.value = hhmm;
  const label = timeLabelEl();
  if (label) label.textContent = hhmm;
  const custom = timeCustomEl();
  if (custom && document.activeElement !== custom) custom.value = hhmm;
  syncTimePopoverSelection(hhmm);
  syncOnceTimeHint();
}

export function syncTimePopoverSelection(hhmm: string): void {
  const [hourStr, minStr] = hhmm.split(":");
  timePresetsEl()
    ?.querySelectorAll<HTMLButtonElement>("[data-preset-time]")
    .forEach((btn) => {
      btn.classList.toggle("is-on", btn.dataset.presetTime === hhmm);
    });
  timeHoursEl()
    ?.querySelectorAll<HTMLButtonElement>("[data-hour]")
    .forEach((btn) => {
      btn.classList.toggle("is-on", btn.dataset.hour === hourStr);
    });
  timeMinutesEl()
    ?.querySelectorAll<HTMLButtonElement>("[data-minute]")
    .forEach((btn) => {
      btn.classList.toggle("is-on", btn.dataset.minute === minStr);
    });
}

export function ensureTimePopoverBuilt(): void {
  const presets = timePresetsEl();
  const hours = timeHoursEl();
  const minutes = timeMinutesEl();
  if (!presets || !hours || !minutes) return;
  if (hours.childElementCount > 0) return;

  for (const preset of TIME_PRESETS) {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "chat-timepicker-preset";
    btn.dataset.presetTime = preset;
    btn.textContent = preset;
    btn.addEventListener("click", () => {
      setScheduleTime(preset);
      closeTimePicker();
    });
    presets.append(btn);
  }

  for (let h = 0; h < 24; h += 1) {
    const hh = String(h).padStart(2, "0");
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "chat-timepicker-cell";
    btn.dataset.hour = hh;
    btn.textContent = hh;
    btn.addEventListener("click", () => {
      const [, mm] = currentHhmm().split(":");
      setScheduleTime(`${hh}:${mm}`);
    });
    hours.append(btn);
  }

  for (let m = 0; m < 60; m += 1) {
    const mm = String(m).padStart(2, "0");
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = m % 5 === 0 ? "chat-timepicker-cell is-step" : "chat-timepicker-cell";
    btn.dataset.minute = mm;
    btn.textContent = mm;
    btn.addEventListener("click", () => {
      const [hh] = currentHhmm().split(":");
      setScheduleTime(`${hh}:${mm}`);
    });
    minutes.append(btn);
  }
}

export function openTimePicker(): void {
  const popover = timePopoverEl();
  const btn = timeBtnEl();
  if (!popover || !btn) return;
  ensureTimePopoverBuilt();
  const hhmm = currentHhmm();
  const custom = timeCustomEl();
  if (custom) custom.value = hhmm;
  syncTimePopoverSelection(hhmm);

  const rect = btn.getBoundingClientRect();
  const spaceBelow = window.innerHeight - rect.bottom;
  popover.classList.toggle("is-up", spaceBelow < 290 && rect.top > 290);

  popover.hidden = false;
  btn.setAttribute("aria-expanded", "true");
  btn.classList.add("is-open");

  window.requestAnimationFrame(() => {
    timeHoursEl()
      ?.querySelector<HTMLElement>(".chat-timepicker-cell.is-on")
      ?.scrollIntoView({ block: "center" });
    timeMinutesEl()
      ?.querySelector<HTMLElement>(".chat-timepicker-cell.is-on")
      ?.scrollIntoView({ block: "center" });
  });
}

export function closeTimePicker(): void {
  const popover = timePopoverEl();
  const btn = timeBtnEl();
  const custom = timeCustomEl();
  if (custom && custom.value.trim()) {
    const parsed = normalizeScheduleHhmm(custom.value);
    if (parsed) setScheduleTime(parsed);
  }
  if (popover) popover.hidden = true;
  if (btn) {
    btn.setAttribute("aria-expanded", "false");
    btn.classList.remove("is-open");
  }
}

export function toggleTimePicker(): void {
  const popover = timePopoverEl();
  if (!popover) return;
  if (popover.hidden) openTimePicker();
  else closeTimePicker();
}

export function syncPolishControls(): void {
  const btn = polishBtnEl();
  const label = polishLabelEl();
  const undo = polishUndoEl();
  const prompt = promptEl();
  if (btn) {
    btn.disabled = scheduleState.polishing || scheduleState.formSaving;
    btn.classList.toggle("is-loading", scheduleState.polishing);
  }
  if (label) {
    label.textContent = scheduleState.polishing ? t("chat.schedulesPolishing") : t("chat.schedulesPolish");
  }
  if (undo) {
    undo.hidden = scheduleState.polishing || scheduleState.prePolishDraft === null;
    undo.disabled = scheduleState.polishing || scheduleState.formSaving;
    undo.textContent = t("chat.schedulesPolishUndo");
  }
  if (prompt) {
    prompt.readOnly = scheduleState.polishing;
    prompt.classList.toggle("is-polishing", scheduleState.polishing);
  }
}

export async function runPolishDraft(): Promise<void> {
  if (scheduleState.polishing || scheduleState.formSaving) return;
  const prompt = promptEl();
  const draft = (prompt?.value || "").trim();
  if (!draft) {
    scheduleState.deps.setStatus(t("chat.schedulesPolishNeedText"), "warn");
    prompt?.focus();
    return;
  }

  scheduleState.polishing = true;
  syncPolishControls();
  try {
    const pick = scheduleState.deps.defaultModelPick?.();
    const polished = await polishSchedulePrompt({
      prompt: draft,
      runtime: pick?.runtime ?? null,
      providerId: pick?.providerId ?? null,
      model: pick?.model ?? null,
      locale: getLocale(),
    });
    const next = polished.trim();
    if (next && prompt) {
      scheduleState.prePolishDraft = draft;
      prompt.value = next;
      resizePromptTextarea();
      prompt.focus();
      const end = prompt.value.length;
      prompt.setSelectionRange(end, end);
      scheduleState.deps.setStatus(t("chat.schedulesPolished"), "ok");
    }
  } catch (error) {
    const raw = error instanceof Error ? error.message : String(error ?? "");
    if (raw.includes("no_model_ready") || raw.includes("official_provider_missing")) {
      scheduleState.deps.setStatus(t("chat.schedulesPolishNoModel"), "warn");
    } else {
      scheduleState.deps.setStatus(friendlyScheduleError(error, "chat.schedulesPolishFailed"), "warn");
    }
  } finally {
    scheduleState.polishing = false;
    syncPolishControls();
  }
}

export function undoPolishDraft(): void {
  if (scheduleState.prePolishDraft === null) return;
  const prompt = promptEl();
  if (prompt) {
    prompt.value = scheduleState.prePolishDraft;
    resizePromptTextarea();
    prompt.focus();
  }
  scheduleState.prePolishDraft = null;
  syncPolishControls();
  scheduleState.deps.setStatus(t("chat.schedulesPolishRestored"), "muted");
}

export function applyFormMode(mode: "schedule" | "oneshot"): void {
  scheduleState.formMode = scheduleState.editingSchedule ? "schedule" : mode;
  const toggle = document.querySelector<HTMLElement>("#chat-schedules-mode-toggle");
  if (toggle) {
    toggle.hidden = Boolean(scheduleState.editingSchedule);
    toggle.querySelectorAll<HTMLButtonElement>("[data-form-mode]").forEach((btn) => {
      const on = btn.dataset.formMode === scheduleState.formMode;
      btn.classList.toggle("is-on", on);
      btn.setAttribute("aria-selected", on ? "true" : "false");
    });
  }
  const whenField = document.querySelector<HTMLElement>("#chat-schedules-when-field");
  const clientField = document.querySelector<HTMLElement>("#chat-schedules-client-field");
  const scenesWrap = document.querySelector<HTMLElement>("#chat-schedules-scenes");
  const days = daysEl();
  const isOnce = scheduleState.formMode === "oneshot";
  if (whenField) whenField.hidden = isOnce;
  if (clientField) clientField.hidden = isOnce;
  if (scenesWrap) scenesWrap.hidden = Boolean(scheduleState.editingSchedule) || isOnce;
  if (days) days.hidden = isOnce || (freqEl()?.value || "daily") !== "weekly";
  paintPoolField();
  paintClientSelect();
  syncFormHeaderAndSave();
}

export function syncFormHeaderAndSave(): void {
  const title = formTitleEl();
  if (title) {
    title.textContent = scheduleState.editingSchedule
      ? t("chat.schedulesFormEditTitle")
      : scheduleState.formMode === "oneshot"
        ? t("chat.scheduleModeOnce")
        : t("chat.schedulesFormNewTitle");
  }
  const save = saveEl();
  if (save) {
    save.disabled = scheduleState.formSaving || scheduleState.polishing;
    save.textContent = scheduleState.formSaving
      ? t("chat.schedulesSaving")
      : scheduleState.formMode === "oneshot"
        ? t("chat.scheduleOneShotSubmit")
        : t("chat.schedulesSave");
  }
  syncPolishControls();
}


export async function ensureInstalledAgents(): Promise<void> {
  if (scheduleState.installedAgentsLoaded) return;
  scheduleState.installedAgentsLoaded = true;
  try {
    scheduleState.installedAgentsCache = await listInstalledAskAgents();
  } catch {
    scheduleState.installedAgentsCache = [];
  }
}

export function makeAgentBadge(runtimeId: string, label: string): HTMLElement {
  const wrap = document.createElement("span");
  wrap.className = "chat-schedules-agent-badge";
  if (runtimeId) {
    const icon = document.createElement("span");
    icon.className = "chat-schedules-agent-icon";
    setAgentBrandIcon(icon, runtimeId);
    wrap.append(icon);
  }
  const text = document.createElement("span");
  text.textContent = label;
  wrap.append(text);
  return wrap;
}

export function paintBindingSelects(selectedProject: string, selectedRuntime: string): void {
  const projEl = projectSelectEl();
  if (projEl) {
    projEl.replaceChildren();
    const defOpt = document.createElement("option");
    defOpt.value = "";
    defOpt.textContent = t("chat.schedulesProjectFollowDefault");
    projEl.append(defOpt);
    const doc = scheduleState.deps.workspaceDoc();
    const names = Object.keys(doc?.workspaces ?? {}).sort((a, b) => a.localeCompare(b));
    for (const name of names) {
      const opt = document.createElement("option");
      opt.value = name;
      opt.textContent = projectDisplayLabel(name, doc);
      projEl.append(opt);
    }
    if (selectedProject && !names.includes(selectedProject)) {
      const extra = document.createElement("option");
      extra.value = selectedProject;
      extra.textContent = selectedProject;
      projEl.append(extra);
    }
    projEl.value = selectedProject;
  }

  const hiddenInput = runtimeInputEl();
  if (hiddenInput) hiddenInput.value = selectedRuntime;
  const chipsHost = runtimeChipsEl();
  if (chipsHost) {
    chipsHost.replaceChildren();
    const seen = new Set<string>();
    const choices: Array<{ id: string; label: string }> = [
      { id: "", label: t("chat.schedulesRuntimeFollowDefault") },
      ...scheduleState.installedAgentsCache,
    ];
    if (!choices.some((c) => c.id === "doctor")) {
      choices.push({ id: "doctor", label: runtimeDisplayLabel("doctor") });
    }
    if (selectedRuntime && !choices.some((c) => c.id === selectedRuntime)) {
      choices.push({ id: selectedRuntime, label: runtimeDisplayLabel(selectedRuntime) });
    }
    for (const item of choices) {
      if (seen.has(item.id)) continue;
      seen.add(item.id);
      const chip = document.createElement("button");
      chip.type = "button";
      chip.className = "chat-schedules-runtime-chip";
      const active = item.id === selectedRuntime;
      chip.classList.toggle("is-on", active);
      chip.setAttribute("role", "radio");
      chip.setAttribute("aria-checked", active ? "true" : "false");
      if (item.id) {
        const icon = document.createElement("span");
        icon.className = "chat-schedules-agent-icon";
        setAgentBrandIcon(icon, item.id);
        chip.append(icon);
      }
      const text = document.createElement("span");
      text.textContent = item.label || runtimeDisplayLabel(item.id);
      chip.append(text);
      chip.addEventListener("click", () => {
        paintBindingSelects(projectSelectEl()?.value ?? "", item.id);
      });
      chipsHost.append(chip);
    }
  }
}

export function openForm(schedule?: TeamupsSchedule, preset?: ScheduleScenePreset): void {
  scheduleState.editingSchedule = schedule ?? null;
  scheduleState.pickedClientId = schedule ? schedule.client_id : null;
  scheduleState.poolMode = schedule?.mode === "advanced";
  scheduleState.prePolishDraft = null;
  closeTimePicker();
  const prompt = promptEl();
  const freq = freqEl();
  const days = daysEl();

  if (schedule) {
    if (prompt) prompt.value = schedule.prompt;
    if (freq) freq.value = schedule.freq || "daily";
    setScheduleTime(schedule.hhmm || "08:00");
    scheduleState.pickedDays.clear();
    const parsed = String(schedule.weekdays || "")
      .split(",")
      .map((part) => Number(part.trim()))
      .filter((day) => day >= 1 && day <= 7);
    for (const day of parsed.length > 0 ? parsed : [1, 2, 3, 4, 5]) scheduleState.pickedDays.add(day);
  } else if (preset) {
    if (prompt) prompt.value = preset.prompt;
    if (freq) freq.value = preset.freq;
    setScheduleTime(preset.hhmm);
    scheduleState.pickedDays.clear();
    for (const day of preset.weekdays.length > 0 ? preset.weekdays : [1, 2, 3, 4, 5]) {
      scheduleState.pickedDays.add(day);
    }
  } else {
    if (prompt) prompt.value = "";
    if (freq) freq.value = "daily";
    setScheduleTime("08:00");
    scheduleState.pickedDays.clear();
    for (const day of [1, 2, 3, 4, 5]) scheduleState.pickedDays.add(day);
  }

  if (days) {
    days.hidden = (freq?.value || "daily") !== "weekly";
  }
  applyFormMode("schedule");
  paintDays();
  paintClientSelect();

  const existingBinding = schedule ? getScheduleBinding(schedule.id, schedule.chat) : null;
  const matchedForForm = schedule ? findScheduleSession(schedule) : undefined;
  const initialProject = schedule
    ? (existingBinding?.projectName ?? matchedForForm?.workspaceName?.trim() ?? "")
    : (sessionWorkspaceName(scheduleState.deps.activeSession(), scheduleState.deps.workspaceDoc()) ?? "");
  const initialRuntime = schedule
    ? (existingBinding?.runtime ?? matchedForForm?.runtime ?? "")
    : (scheduleState.deps.activeSession().runtime ?? "");
  paintBindingSelects(initialProject, initialRuntime);
  if (!scheduleState.installedAgentsLoaded) {
    void ensureInstalledAgents().then(() => {
      paintBindingSelects(
        projectSelectEl()?.value ?? initialProject,
        runtimeInputEl()?.value ?? initialRuntime,
      );
    });
  }

  closeScheduleDrawer();
  document.querySelector<HTMLElement>("#chat-assistant-tasks-pane")?.classList.add("is-form-open");
  formEl()?.removeAttribute("hidden");
  paintSchedules();
  resizePromptTextarea();
  prompt?.focus();

  if (!scheduleState.ownClientId || !scheduleState.ownComputerName) {
    void ensureOwnClientInfo().then(() => {
      paintClientSelect();
      paintGuard();
    });
  }
}

export function closeForm(): void {
  scheduleState.editingSchedule = null;
  scheduleState.pickedClientId = null;
  scheduleState.poolMode = false;
  scheduleState.prePolishDraft = null;
  closeTimePicker();
  formEl()?.setAttribute("hidden", "true");
  document.querySelector<HTMLElement>("#chat-assistant-tasks-pane")?.classList.remove("is-form-open");
  const prompt = promptEl();
  if (prompt) {
    prompt.value = "";
    prompt.style.height = "";
  }
  syncPolishControls();
  paintSchedules();
}

export async function submitForm(event: Event): Promise<void> {
  event.preventDefault();
  if (scheduleState.formSaving) return;
  const prompt = (promptEl()?.value || "").trim();
  if (!prompt) {
    scheduleState.deps.setStatus(t("chat.schedulesNeedPrompt"), "warn");
    promptEl()?.focus();
    return;
  }

  if (!scheduleState.editingSchedule && scheduleState.formMode === "oneshot") {
    const boundProject = (projectSelectEl()?.value || "").trim();
    const boundRuntime = (runtimeInputEl()?.value || "").trim();
    const doc = scheduleState.deps.workspaceDoc();
    const workspacePath =
      boundProject && doc ? doc.workspaces[boundProject]?.path?.trim() || null : null;
    scheduleState.formSaving = true;
    syncFormHeaderAndSave();
    try {
      const decision = await proactiveDispatchPreview(
        buildDispatchRequest({
          taskId: `oneshot-${Date.now()}`,
          title: prompt.slice(0, 60),
          kind: "general",
          prompt,
          projectPath: workspacePath,
          workspaceName: boundProject || null,
          preferredRuntime: boundRuntime || null,
        }),
      ).catch(() => null);
      const effectiveRuntime = decision?.runtime || boundRuntime;
      const sessionId = await scheduleState.deps.dispatchOneShotTask?.({
        prompt,
        projectName: boundProject,
        runtime: effectiveRuntime,
      });
      closeForm();
      if (sessionId) {
        if (decision) {
          const roleLabel = resolveSpecialistLabel(
            decision.slotId,
            scheduleState.brainConfig?.specialists,
          );
          recordSessionDispatch(sessionId, "general", decision, roleLabel);
        }
        scheduleState.deps.setStatus(t("chat.scheduleOneShotStarted"), "ok");
        selectSessionCard(sessionId);
      }
    } catch (error) {
      scheduleState.deps.setStatus(friendlyScheduleError(error, "chat.schedulesSaveFailed"), "error");
    } finally {
      scheduleState.formSaving = false;
      syncFormHeaderAndSave();
    }
    return;
  }

  const freq = freqEl()?.value || "daily";
  if (freq === "weekly" && scheduleState.pickedDays.size === 0) {
    scheduleState.deps.setStatus(t("chat.schedulesNeedDay"), "warn");
    return;
  }
  const hhmm = currentHhmm();
  const weekdays = freq === "weekly" ? [...scheduleState.pickedDays].sort((a, b) => a - b).join(",") : "";
  const tz = Intl.DateTimeFormat().resolvedOptions().timeZone || "Asia/Shanghai";

  scheduleState.formSaving = true;
  syncFormHeaderAndSave();
  try {
    await ensureOwnClientInfo();
    const select = clientEl();
    const rawValue = select ? select.value : effectiveSelectedClientId();
    const clientId = rawValue === SELF_PLACEHOLDER ? scheduleState.ownClientId : rawValue;
    const pickedPc = clientId ? scheduleState.computersCache.find((pc) => pc.id === clientId) : undefined;
    const clientName =
      pickedPc?.name ||
      (clientId && clientId === scheduleState.ownClientId ? scheduleState.ownComputerName : "") ||
      (scheduleState.editingSchedule && scheduleState.editingSchedule.client_id === clientId
        ? scheduleState.editingSchedule.client_name
        : "");

    const boundProject = (projectSelectEl()?.value || "").trim();
    const boundRuntime = (runtimeInputEl()?.value || "").trim();
    const effectiveHhmm =
      freq === "once" ? alignOnceHhmmToServer(hhmm, Date.now(), scheduleState.serverClockOffsetMs) : hhmm;

    if (scheduleState.editingSchedule) {
      const updated = await teamupsUpdateSchedule(scheduleState.editingSchedule.id, {
        prompt,
        freq,
        hhmm: effectiveHhmm,
        weekdays,
        tz,
        clientId,
        ...(clientId && clientName ? { clientName } : {}),
        projectName: boundProject,
        runtime: boundRuntime,
        mode: scheduleState.poolMode ? "advanced" : "normal",
      });
      saveScheduleBinding(
        updated.id,
        { projectName: boundProject, runtime: boundRuntime },
        updated.chat,
      );
      scheduleState.schedulesCache = scheduleState.schedulesCache.map((item) => (item.id === updated.id ? updated : item));
      closeForm();
      scheduleState.deps.setStatus(t("chat.schedulesUpdated"), "ok");
    } else {
      const created = await teamupsCreateSchedule({
        prompt,
        freq,
        hhmm: effectiveHhmm,
        weekdays,
        tz,
        client_id: clientId,
        ...(clientId && clientName ? { client_name: clientName } : {}),
        project_name: boundProject,
        runtime: boundRuntime,
        mode: scheduleState.poolMode ? "advanced" : "normal",
      });
      saveScheduleBinding(
        created.id,
        { projectName: boundProject, runtime: boundRuntime },
        created.chat,
      );
      closeForm();
      scheduleState.deps.setStatus(t("chat.schedulesSaved"), "ok");
    }
    void loadSchedules({ silent: true });
  } catch (error) {
    scheduleState.deps.setStatus(friendlyScheduleError(error, "chat.schedulesSaveFailed"), "error");
    paintSchedules();
  } finally {
    scheduleState.formSaving = false;
    syncFormHeaderAndSave();
  }
}

export function paintManageChrome(): void {
  const bind = document.querySelector<HTMLElement>("#chat-schedules-bind");
  if (bind) bind.textContent = t("chat.schedulesRunOn");
  const promptBox = promptEl();
  if (promptBox) promptBox.placeholder = t("chat.schedulesPromptPlaceholder");
  syncFormHeaderAndSave();
  paintClientSelect();
}

// ---- 场景模板（原有能力） ----

export function useScene(scene: ScheduleScene): void {
  const preset = scheduleScenePreset(scene);
  if (scheduleState.channelSignedIn === false) {
    paintGuard();
    guardEl()?.scrollIntoView({ block: "nearest", behavior: "smooth" });
    scheduleState.deps.setStatus(t("chat.schedulesGuardSignIn"), "warn");
    return;
  }
  openForm(undefined, preset);
  scheduleState.deps.setStatus(t("chat.scheduleFilled"), "ok");
}
