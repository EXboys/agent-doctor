/** Schedule overlay: bind the page and keep the public helpers stable. */

import { listen } from "@tauri-apps/api/event";
import { closeChatSettings } from "../settings-page";
import { t } from "../../i18n";
import {
  closeFilesPanel,
  closeKnowledgePage,
  closeResourcesMainPage,
  isSchedulePageOpen,
  leaveChatOverlayPages,
  syncWorkspaceModeTabs,
} from "../overlay-pages";
import {
  SCHEDULE_SCENES,
  scheduleSceneIntro,
  scheduleSceneTitle,
  scheduleSceneWhen,
  type ScheduleScene,
} from "./prompts";
import {
  shellEl,
  mainEl,
  pageEl,
  openEl,
  gridEl,
  guardActionEl,
  emptyNewEl,
  newEl,
  formEl,
  polishBtnEl,
  polishUndoEl,
  promptEl,
  freqEl,
  timePickerWrapEl,
  timeBtnEl,
  timePopoverEl,
  timeCustomEl,
  timeDoneEl,
  daysEl,
  clientEl,
  refreshEl,
  viewToggleEl,
  drawerBackdropEl,
} from "./dom";
import { hydrateProactiveLocalState } from "../proactive/local-state-sync";
import { scheduleState, type Deps } from "./state";
import { applyScheduleView, closeScheduleDrawer, paintFilterBar } from "./board";
import { applyFormMode, closeForm, closeTimePicker, currentHhmm, ensureInstalledAgents, openForm, paintClientSelect, paintDays, paintManageChrome, resizePromptTextarea, runPolishDraft, setScheduleTime, submitForm, syncOnceTimeHint, toggleTimePicker, undoPolishDraft, useScene } from "./form";
import { hasDailyPlanSchedule, normalizeScheduleHhmm } from "./format";
import { ensureOwnClientInfo, handleGuardAction, loadSchedules, paintGuard, paintSchedules } from "./manage";
import { bindAutonomyControls, paintAutonomyCard, paintPlans, saveScenesPref, startPlanWatch, syncScenesSection } from "./proactive-ui";
import { applyAssistantTab, bindRolesControls, paintRolesSection } from "./roles-ui";

export function paint(): void {
  const grid = gridEl();
  if (!grid) return;
  const planExists = hasDailyPlanSchedule();
  grid.replaceChildren();
  for (const scene of SCHEDULE_SCENES) {
    const button = document.createElement("button");
    button.type = "button";
    button.className =
      scene === "plan" && !planExists ? "chat-schedule-card is-plan" : "chat-schedule-card";
    button.dataset.scheduleScene = scene;
    const when = document.createElement("span");
    when.className = "chat-schedule-card-when";
    when.textContent = scheduleSceneWhen(scene);
    if (scene === "plan") {
      const mark = document.createElement("em");
      if (planExists) {
        mark.className = "is-added";
        mark.textContent = t("chat.scheduleScenesAdded");
      } else {
        mark.textContent = t("chat.scheduleScenesRecommended");
      }
      when.append(mark);
    }
    const title = document.createElement("strong");
    title.textContent = scheduleSceneTitle(scene);
    const intro = document.createElement("span");
    intro.textContent = scheduleSceneIntro(scene);
    button.append(when, title, intro);
    grid.append(button);
  }
  const customBtn = document.createElement("button");
  customBtn.type = "button";
  customBtn.className = "chat-schedule-card is-custom";
  customBtn.addEventListener("click", () => openForm());
  const customWhen = document.createElement("span");
  customWhen.className = "chat-schedule-card-when";
  customWhen.textContent = t("chat.scheduleCustomWhen");
  const customTitle = document.createElement("strong");
  customTitle.textContent = t("chat.scheduleCustom");
  const customIntro = document.createElement("span");
  customIntro.textContent = t("chat.scheduleCustomIntro");
  customBtn.append(customWhen, customTitle, customIntro);
  grid.append(customBtn);
}


export function openSchedule(): void {
  closeFilesPanel();
  closeKnowledgePage();
  closeResourcesMainPage();
  closeChatSettings();
  shellEl()?.classList.add("is-schedule");
  mainEl()?.classList.add("is-schedule");
  const page = pageEl();
  if (page) {
    page.hidden = false;
    page.setAttribute("aria-hidden", "false");
  }
  openEl()?.classList.add("is-on");
  openEl()?.setAttribute("aria-pressed", "true");
  syncWorkspaceModeTabs();
  paint();
  paintAutonomyCard();
  paintFilterBar();
  paintPlans();
  paintManageChrome();
  paintSchedules();
  applyAssistantTab(scheduleState.assistantTab);
  void loadSchedules({ silent: scheduleState.schedulesLoaded });
}


export function syncScheduleLabels(): void {
  paintAutonomyCard();
  paintRolesSection();
  paintPlans();
  if (isSchedulePageOpen()) {
    paint();
    paintManageChrome();
    paintSchedules();
    if (daysEl() && !daysEl()!.hidden) paintDays();
  }
}

export function bindSchedule(next: Deps): void {
  scheduleState.deps = next;
  void hydrateProactiveLocalState(() => {
    if (isSchedulePageOpen()) paintSchedules();
  });
  void ensureOwnClientInfo().then(() => {
    paintClientSelect();
  });
  void ensureInstalledAgents().then(() => {
    if (isSchedulePageOpen()) paintFilterBar();
  });
  document.querySelector<HTMLButtonElement>("#chat-mode-chat")?.addEventListener("click", () => {
    leaveChatOverlayPages();
    syncWorkspaceModeTabs();
  });
  openEl()?.addEventListener("click", () => {
    if (!isSchedulePageOpen()) openSchedule();
  });
  document.querySelector<HTMLElement>("#chat-schedules-mode-toggle")?.addEventListener("click", (event) => {
    const btn = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-form-mode]");
    const next = btn?.dataset.formMode;
    if (next === "schedule" || next === "oneshot") {
      applyFormMode(next);
    }
  });
  document
    .querySelector<HTMLButtonElement>("#chat-schedules-col-add")
    ?.addEventListener("click", () => openForm());
  drawerBackdropEl()?.addEventListener("click", () => closeScheduleDrawer());
  document.addEventListener("keydown", (event) => {
    if (event.key !== "Escape" || !isSchedulePageOpen()) return;
    if (formEl() && !formEl()!.hidden) {
      closeForm();
      return;
    }
    if (scheduleState.drawerSelection !== null) {
      closeScheduleDrawer();
    }
  });
  viewToggleEl()?.addEventListener("click", () => {
    const next = scheduleState.scheduleView === "board" ? "list" : "board";
    applyScheduleView(next, true);
  });
  applyScheduleView(scheduleState.scheduleView);
  bindRolesControls();
  applyAssistantTab(scheduleState.assistantTab);
  syncWorkspaceModeTabs();
  gridEl()?.addEventListener("click", (event) => {
    const button = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-schedule-scene]");
    const scene = button?.dataset.scheduleScene;
    if (!scene || !SCHEDULE_SCENES.includes(scene as ScheduleScene)) return;
    useScene(scene as ScheduleScene);
  });
  guardActionEl()?.addEventListener("click", () => void handleGuardAction());
  refreshEl()?.addEventListener("click", () => void loadSchedules());
  newEl()?.addEventListener("click", () => openForm());
  emptyNewEl()?.addEventListener("click", () => openForm());
  document.querySelector<HTMLInputElement>("#chat-schedules-pool")?.addEventListener("change", (event) => {
    const box = event.currentTarget as HTMLInputElement;
    scheduleState.poolMode = box.checked;
    scheduleState.pickedClientId = box.checked ? "" : null;
    paintClientSelect();
  });
  document
    .querySelector("#chat-schedules-cancel")
    ?.addEventListener("click", () => closeForm());
  polishBtnEl()?.addEventListener("click", () => void runPolishDraft());
  polishUndoEl()?.addEventListener("click", () => undoPolishDraft());
  timeBtnEl()?.addEventListener("click", (event) => {
    event.stopPropagation();
    toggleTimePicker();
  });
  timeDoneEl()?.addEventListener("click", () => closeTimePicker());
  timeCustomEl()?.addEventListener("keydown", (event) => {
    if (event.key === "Enter") {
      event.preventDefault();
      const parsed = normalizeScheduleHhmm(timeCustomEl()?.value || "");
      if (parsed) {
        setScheduleTime(parsed);
        closeTimePicker();
      }
    } else if (event.key === "Escape") {
      event.preventDefault();
      closeTimePicker();
    }
  });
  timeCustomEl()?.addEventListener("blur", () => {
    const parsed = normalizeScheduleHhmm(timeCustomEl()?.value || "");
    if (parsed) setScheduleTime(parsed);
    else if (timeCustomEl()) timeCustomEl()!.value = currentHhmm();
  });
  document.addEventListener("pointerdown", (event) => {
    const popover = timePopoverEl();
    if (!popover || popover.hidden) return;
    const wrap = timePickerWrapEl();
    if (wrap && !wrap.contains(event.target as Node)) {
      closeTimePicker();
    }
  });
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && timePopoverEl() && !timePopoverEl()!.hidden) {
      event.stopPropagation();
      closeTimePicker();
    }
  });
  promptEl()?.addEventListener("input", () => resizePromptTextarea());
  promptEl()?.addEventListener("keydown", (event) => {
    if ((event.metaKey || event.ctrlKey) && event.key === "Enter") {
      event.preventDefault();
      formEl()?.requestSubmit();
    } else if (event.key === "Escape" && !(promptEl()?.value || "").trim()) {
      event.preventDefault();
      closeForm();
    }
  });
  freqEl()?.addEventListener("change", () => {
    const box = daysEl();
    if (box) {
      if (freqEl()?.value === "weekly") {
        box.hidden = false;
        paintDays();
      } else {
        box.hidden = true;
      }
    }
    syncOnceTimeHint();
  });
  clientEl()?.addEventListener("change", () => {
    scheduleState.pickedClientId = clientEl()?.value ?? null;
    paintGuard();
  });
  formEl()?.addEventListener("submit", (event) => void submitForm(event));
  void listen("teamups-account-changed", () => {
    scheduleState.loginWaiting = false;
    scheduleState.schedulesLoaded = false;
    if (isSchedulePageOpen()) void loadSchedules();
  });
  document.querySelector<HTMLButtonElement>("#chat-schedules-scenes-toggle")?.addEventListener("click", () => {
    const currentlyOpen =
      scheduleState.scenesManualOpen !== null
        ? scheduleState.scenesManualOpen
        : (scheduleState.scenesSessionDefault ?? scheduleState.schedulesCache.length === 0);
    scheduleState.scenesManualOpen = !currentlyOpen;
    saveScenesPref(scheduleState.scenesManualOpen);
    syncScenesSection();
  });
  document.addEventListener("click", () => {
    if (scheduleState.openFilterMenu !== null) {
      scheduleState.openFilterMenu = null;
      paintFilterBar();
    }
  });
  document.addEventListener("ad-sidebar-collapsed", () => paintPlans());
  bindAutonomyControls();
  paintAutonomyCard();
  syncScenesSection();
  paintPlans();
  startPlanWatch();
  void loadSchedules({ silent: true });
}

export type { ScheduleClientOptionsResult } from "./format";
export {
  buildScheduleClientOptions,
  latestSessionInSelectedProject,
  normalizeScheduleHhmm,
} from "./format";
export { refreshProactiveSurfaces } from "./proactive-ui";
