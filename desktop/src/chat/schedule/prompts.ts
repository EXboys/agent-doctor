import { t, type MessageKey } from "../../i18n";
import type { TaskMode } from "../proactive/types";

/** Scene cards for the schedule page. Clicking a card pre-fills the unified schedule form. */
export const SCHEDULE_SCENES = ["plan", "morning", "wrap", "weekly", "watch", "once", "repeat"] as const;

export type ScheduleScene = (typeof SCHEDULE_SCENES)[number];

export type ScheduleScenePreset = {
  scene: ScheduleScene;
  mode: TaskMode;
  freq: "daily" | "weekly";
  hhmm: string;
  weekdays: number[];
  prompt: string;
};

const SCENE_KEYS: Record<
  ScheduleScene,
  {
    title: MessageKey;
    intro: MessageKey;
    when: MessageKey;
    what: MessageKey;
    mode: TaskMode;
    freq: "daily" | "weekly";
    hhmm: string;
    weekdays: number[];
  }
> = {
  plan: {
    title: "chat.schedulePlan",
    intro: "chat.schedulePlanIntro",
    when: "chat.schedulePlanWhen",
    what: "chat.schedulePlanWhat",
    mode: "plan",
    freq: "weekly",
    hhmm: "09:00",
    weekdays: [1, 2, 3, 4, 5],
  },
  morning: {
    title: "chat.scheduleMorning",
    intro: "chat.scheduleMorningIntro",
    when: "chat.scheduleMorningWhen",
    what: "chat.scheduleMorningWhat",
    mode: "digest",
    freq: "weekly",
    hhmm: "09:00",
    weekdays: [1, 2, 3, 4, 5],
  },
  wrap: {
    title: "chat.scheduleWrap",
    intro: "chat.scheduleWrapIntro",
    when: "chat.scheduleWrapWhen",
    what: "chat.scheduleWrapWhat",
    mode: "digest",
    freq: "weekly",
    hhmm: "18:00",
    weekdays: [1, 2, 3, 4, 5],
  },
  weekly: {
    title: "chat.scheduleWeekly",
    intro: "chat.scheduleWeeklyIntro",
    when: "chat.scheduleWeeklyWhen",
    what: "chat.scheduleWeeklyWhat",
    mode: "digest",
    freq: "weekly",
    hhmm: "09:00",
    weekdays: [1],
  },
  watch: {
    title: "chat.scheduleWatch",
    intro: "chat.scheduleWatchIntro",
    when: "chat.scheduleWatchWhen",
    what: "chat.scheduleWatchWhat",
    mode: "watch",
    freq: "daily",
    hhmm: "10:00",
    weekdays: [1, 2, 3, 4, 5],
  },
  once: {
    title: "chat.scheduleOnce",
    intro: "chat.scheduleOnceIntro",
    when: "chat.scheduleOnceWhen",
    what: "chat.scheduleOnceWhat",
    mode: "digest",
    freq: "daily",
    hhmm: "15:00",
    weekdays: [1, 2, 3, 4, 5],
  },
  repeat: {
    title: "chat.scheduleRepeat",
    intro: "chat.scheduleRepeatIntro",
    when: "chat.scheduleRepeatWhen",
    what: "chat.scheduleRepeatWhat",
    mode: "watch",
    freq: "daily",
    hhmm: "12:00",
    weekdays: [1, 2, 3, 4, 5],
  },
};

export function scheduleSceneTitle(scene: ScheduleScene): string {
  return t(SCENE_KEYS[scene].title);
}

export function scheduleSceneIntro(scene: ScheduleScene): string {
  return t(SCENE_KEYS[scene].intro);
}

export function scheduleSceneWhen(scene: ScheduleScene): string {
  return t(SCENE_KEYS[scene].when);
}

/** Pre-filled unified schedule form values for a scene card (single alarm owned by Agent Doctor). */
export function scheduleScenePreset(scene: ScheduleScene): ScheduleScenePreset {
  const cfg = SCENE_KEYS[scene];
  return {
    scene,
    mode: cfg.mode,
    freq: cfg.freq,
    hhmm: cfg.hhmm,
    weekdays: [...cfg.weekdays],
    prompt: t(cfg.what),
  };
}

/** How this agent should create the job. Slash names are hints for the agent, not a command the app runs. */
export function scheduleHow(runtime: string): string {
  if (runtime === "hermes") return t("chat.scheduleHowHermes");
  if (runtime === "openclaw") return t("chat.scheduleHowOpenclaw");
  if (runtime === "claude-code") return t("chat.scheduleHowClaude");
  return t("chat.scheduleHowOther");
}

export function schedulePrompt(scene: ScheduleScene, runtime: string): string {
  const keys = SCENE_KEYS[scene];
  return t("chat.schedulePrompt", {
    when: t(keys.when),
    what: t(keys.what),
    how: scheduleHow(runtime),
  });
}
