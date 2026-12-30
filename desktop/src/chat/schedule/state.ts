import type { WorkspaceDoc } from "../../ask-resources";
import type { BrainConfig, ProjectSubagent, TeamupsComputer, TeamupsSchedule } from "../../ipc";
import type { LiveTaskView } from "../live-tasks";
import type { DailyPlan, TaskPermission, TaskProposal } from "../proactive/types";
import type { ChatSession } from "../types";

export type Deps = {
  activeSession: () => ChatSession;
  sessions: () => ChatSession[];
  workspaceDoc: () => WorkspaceDoc | null;
  switchSession: (id: string) => void;
  fillPrompt: (text: string) => void;
  setStatus: (text: string, tone?: "ok" | "warn" | "muted" | "error") => void;
  liveTasks?: () => LiveTaskView[];
  onLiveTasksChange?: (fn: () => void) => () => void;
  stopLiveTask?: (sessionId: string) => Promise<void>;
  prewarmChat?: (opts?: { fastTurn?: boolean }) => void;
  defaultModelPick?: () => {
    runtime: string;
    providerId: string | null;
    model: string | null;
  };
  sendFollowUp?: (sessionId: string, text: string) => Promise<boolean>;
  dispatchOneShotTask?: (opts: {
    prompt: string;
    projectName: string;
    runtime: string;
    permission?: TaskPermission;
  }) => Promise<string | null>;
};

export const SELF_PLACEHOLDER = "__self__";
export const TIME_PRESETS = ["08:00", "09:00", "12:00", "18:00", "21:00"] as const;
export const SCHEDULE_VIEW_KEY = "agent-doctor.schedule.view.v1";
export const RECOVER_KEY = "agent-doctor.proactive.recovered.v1";
export const SCENES_OPEN_KEY = "agent-doctor.schedule.scenes-open.v1";

export type DrawerSelection =
  | { kind: "schedule"; scheduleId: string }
  | { kind: "session"; sessionId: string }
  | { kind: "proposal"; plan: DailyPlan; proposal: TaskProposal }
  | null;

function initialScheduleView(): "board" | "list" {
  try {
    return localStorage.getItem(SCHEDULE_VIEW_KEY) === "list" ? "list" : "board";
  } catch {
    return "board";
  }
}

function loadScenesPref(): boolean | null {
  try {
    const raw = localStorage.getItem(SCENES_OPEN_KEY);
    if (raw === "1") return true;
    if (raw === "0") return false;
  } catch {
    /* ignore storage errors */
  }
  return null;
}

/** Shared mutable state for the schedule overlay modules. */
export const scheduleState = {
  drawerSelection: null as DrawerSelection,
  drawerRunNote: null as { scheduleId: string; text: string; tone: "ok" | "warn" | "error" } | null,
  formMode: "schedule" as "schedule" | "oneshot",
  filterProject: "",
  filterRuntime: "",
  scheduleView: initialScheduleView(),
  deps: {
    activeSession: () => {
      throw new Error("schedule page is not bound");
    },
    sessions: () => [],
    workspaceDoc: () => null,
    switchSession: () => {},
    fillPrompt: () => {},
    setStatus: () => {},
  } as Deps,
  schedulesCache: [] as TeamupsSchedule[],
  computersCache: [] as TeamupsComputer[],
  ownClientId: "",
  ownComputerName: "",
  schedulesLoaded: false,
  schedulesLoading: false,
  formSaving: false,
  polishing: false,
  prePolishDraft: null as string | null,
  editingSchedule: null as TeamupsSchedule | null,
  /** `null` 表示跟随当前表单默认（新建=本机，编辑=原绑定），非 `null` 表示用户已明确选过。 */
  pickedClientId: null as string | null,
  poolMode: false,
  channelSignedIn: null as boolean | null,
  channelEnabled: true,
  loginWaiting: false,
  planAskBusy: false,
  planAskNote: "",
  planWatchStarted: false,
  pickedDays: new Set<number>([1, 2, 3, 4, 5]),
  runningElapsedTimer: null as number | null,
  serverClockOffsetMs: 0,
  installedAgentsCache: [] as Array<{ id: string; label: string }>,
  installedAgentsLoaded: false,
  localPlanSessionId: null as string | null,
  dismissedToastPlanKey: "",
  notifiedSystemPlanKey: "",
  openFilterMenu: null as "project" | "runtime" | null,
  autonomyEvaluating: false,
  scenesManualOpen: loadScenesPref() as boolean | null,
  scenesSessionDefault: null as boolean | null,
  dispatchedCloudProposals: new Set<string>(),
  cloudPlanSyncInFlight: false,
  brainConfig: null as BrainConfig | null,
  brainConfigLoaded: false,
  projectSubagents: [] as ProjectSubagent[],
  projectSubagentsFor: "",
  selectedRoleProject: "",
  assistantTab: "tasks" as "live" | "tasks" | "roles",
  rolesSubTab: "brain" as "brain" | "specialists",
  roleEditorOpen: false,
  editingRoleId: null as string | null,
  editingRoleScope: "global" as "global" | "project",
};
