/** DOM lookups for the schedule overlay. */

export const shellEl = () => document.querySelector<HTMLElement>("#chat-shell");
export const mainEl = () => document.querySelector<HTMLElement>("#chat-main");
export const pageEl = () => document.querySelector<HTMLElement>("#chat-schedule");
export const openEl = () => document.querySelector<HTMLButtonElement>("#chat-schedule-open");
export const gridEl = () => document.querySelector<HTMLElement>("#chat-schedule-grid");
export const guardEl = () => document.querySelector<HTMLElement>("#chat-schedules-guard");
export const guardTextEl = () => document.querySelector<HTMLElement>("#chat-schedules-guard-text");
export const guardActionEl = () => document.querySelector<HTMLButtonElement>("#chat-schedules-guard-action");
export const listEl = () => document.querySelector<HTMLElement>("#chat-schedules-list");
export const emptyEl = () => document.querySelector<HTMLElement>("#chat-schedules-empty");
export const emptyTextEl = () => document.querySelector<HTMLElement>("#chat-schedules-empty-text");
export const emptyNewEl = () => document.querySelector<HTMLButtonElement>("#chat-schedules-empty-new");
export const newEl = () => document.querySelector<HTMLButtonElement>("#chat-schedules-new");
export const formEl = () => document.querySelector<HTMLFormElement>("#chat-schedules-form");
export const formTitleEl = () => document.querySelector<HTMLElement>("#chat-schedules-form-title");
export const polishBtnEl = () => document.querySelector<HTMLButtonElement>("#chat-schedules-polish");
export const polishLabelEl = () => document.querySelector<HTMLElement>("#chat-schedules-polish-label");
export const polishUndoEl = () => document.querySelector<HTMLButtonElement>("#chat-schedules-polish-undo");
export const promptEl = () => document.querySelector<HTMLTextAreaElement>("#chat-schedules-prompt");
export const freqEl = () => document.querySelector<HTMLSelectElement>("#chat-schedules-freq");
export const timePickerWrapEl = () => document.querySelector<HTMLElement>("#chat-schedules-timepicker");
export const timeEl = () => document.querySelector<HTMLInputElement>("#chat-schedules-time");
export const timeBtnEl = () => document.querySelector<HTMLButtonElement>("#chat-schedules-time-btn");
export const timeLabelEl = () => document.querySelector<HTMLElement>("#chat-schedules-time-label");
export const timePopoverEl = () => document.querySelector<HTMLElement>("#chat-schedules-time-popover");
export const timePresetsEl = () => document.querySelector<HTMLElement>("#chat-schedules-time-presets");
export const timeHoursEl = () => document.querySelector<HTMLElement>("#chat-schedules-time-hours");
export const timeMinutesEl = () => document.querySelector<HTMLElement>("#chat-schedules-time-minutes");
export const timeCustomEl = () => document.querySelector<HTMLInputElement>("#chat-schedules-time-custom");
export const timeDoneEl = () => document.querySelector<HTMLButtonElement>("#chat-schedules-time-done");
export const daysEl = () => document.querySelector<HTMLElement>("#chat-schedules-days");
export const clientEl = () => document.querySelector<HTMLSelectElement>("#chat-schedules-client");
export const saveEl = () => document.querySelector<HTMLButtonElement>("#chat-schedules-save");
export const refreshEl = () => document.querySelector<HTMLButtonElement>("#chat-schedules-refresh");
export const countEl = () => document.querySelector<HTMLElement>("#chat-schedules-count");
export const runningStageEl = () => document.querySelector<HTMLElement>("#chat-schedule-stage-running");
export const runningCountEl = () => document.querySelector<HTMLElement>("#chat-schedules-running-count");
export const runningListEl = () => document.querySelector<HTMLElement>("#chat-schedules-running-list");
export const runningEmptyEl = () => document.querySelector<HTMLElement>("#chat-schedules-running-empty");
export const waitingListEl = () => document.querySelector<HTMLElement>("#chat-schedules-waiting");
export const pendingColCountEl = () =>
  document.querySelector<HTMLElement>("#chat-schedules-pending-col-count");
export const doneStageEl = () => document.querySelector<HTMLElement>("#chat-schedule-stage-done");
export const doneCountEl = () => document.querySelector<HTMLElement>("#chat-schedules-done-count");
export const doneListEl = () => document.querySelector<HTMLElement>("#chat-schedules-done-list");
export const doneEmptyEl = () => document.querySelector<HTMLElement>("#chat-schedules-done-empty");
export const viewToggleEl = () => document.querySelector<HTMLElement>("#chat-schedule-view-toggle");
export const drawerEl = () => document.querySelector<HTMLElement>("#chat-schedule-drawer");
export const drawerBackdropEl = () =>
  document.querySelector<HTMLElement>("#chat-schedule-drawer-backdrop");
export const projectSelectEl = () =>
  document.querySelector<HTMLSelectElement>("#chat-schedules-project");
export const runtimeInputEl = () =>
  document.querySelector<HTMLInputElement>("#chat-schedules-runtime");
export const runtimeChipsEl = () =>
  document.querySelector<HTMLElement>("#chat-schedules-runtime-chips");
