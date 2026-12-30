/** "Learned" tab on the roles page: what the assistant picked up, and what was kept. */

import { getLocale, t } from "../../i18n";
import {
  computerDeleteSavedSkill,
  computerListSavedSkills,
  computerListSkillDrafts,
  computerSaveSkillDraft,
  type ComputerSkillDraftItem,
  type SavedComputerSkillItem,
} from "../../ipc";
import type { DailyPlan, TaskSpec } from "../proactive/types";
import { humanizeSkillSteps, skillAppName } from "../skill-steps";
import { scheduleState } from "./state";

/** Older versions stored "not now" here; keep honouring it. */
const DISMISSED_KEY = "agent-doctor.proactive.skill-drafts-seen.v1";
const VIEWED_KEY = "agent-doctor.learned.viewed.v1";

const draftKey = (item: ComputerSkillDraftItem): string => `${item.slug}::${item.preview}`;

function readKeys(storageKey: string): Set<string> {
  try {
    const parsed: unknown = JSON.parse(localStorage.getItem(storageKey) ?? "[]");
    return new Set(Array.isArray(parsed) ? parsed.filter((x): x is string => typeof x === "string") : []);
  } catch {
    return new Set();
  }
}

function addKeys(storageKey: string, keys: string[]): void {
  if (keys.length === 0) return;
  try {
    localStorage.setItem(storageKey, JSON.stringify([...readKeys(storageKey), ...keys].slice(-60)));
  } catch {
    /* ignore storage errors */
  }
}

let drafts: ComputerSkillDraftItem[] = [];
let saved: SavedComputerSkillItem[] = [];
let loadSeq = 0;
/** Rows that keep their dot while the tab stays open. */
let freshNow = new Set<string>();
let openSlug: string | null = null;
let note: { slug: string; text: string } | null = null;

const ICON_SPARK =
  '<svg width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M8 1.75 9.65 6.35 14.25 8 9.65 9.65 8 14.25 6.35 9.65 1.75 8 6.35 6.35 8 1.75Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round"/></svg>';
const ICON_KEPT =
  '<svg width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M4 2.5h8v11L8 10.75 4 13.5v-11Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round"/></svg>';
const ICON_CLOSE =
  '<svg width="13" height="13" viewBox="0 0 16 16" fill="none" aria-hidden="true"><path d="M4 4l8 8M12 4l-8 8" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>';
const ICON_DELETE =
  '<svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true"><path d="M3 4.5h10M6.5 4.5V3h3v1.5M4.5 4.5l.5 8.5h6l.5-8.5" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"/></svg>';

const isOpen = (): boolean =>
  scheduleState.assistantTab === "roles" && scheduleState.rolesSubTab === "learned";

function visibleDrafts(): ComputerSkillDraftItem[] {
  const kept = new Set(saved.map((item) => item.slug));
  const dismissed = readKeys(DISMISSED_KEY);
  return drafts.filter((item) => !kept.has(item.slug) && !dismissed.has(draftKey(item)));
}

function textBtn(label: string, onClick: (btn: HTMLButtonElement) => void): HTMLButtonElement {
  const btn = document.createElement("button");
  btn.type = "button";
  btn.className = "chat-line-btn";
  btn.textContent = label;
  btn.addEventListener("click", () => onClick(btn));
  return btn;
}

function iconBtn(icon: string, label: string, onClick: (btn: HTMLButtonElement) => void): HTMLButtonElement {
  const btn = document.createElement("button");
  btn.type = "button";
  btn.className = "chat-task-icon-btn";
  btn.title = label;
  btn.setAttribute("aria-label", label);
  btn.innerHTML = icon;
  btn.addEventListener("click", () => onClick(btn));
  return btn;
}

function learnedRow(opts: {
  slug: string;
  icon: string;
  name: string;
  steps: string;
  isNew?: boolean;
  actions: HTMLElement[];
  onOpen?: () => void;
}): HTMLElement {
  const row = document.createElement("div");
  row.className = `chat-task-row chat-learned-row${opts.onOpen ? "" : " is-static"}`;

  const icon = document.createElement("span");
  icon.className = "chat-task-row-icon";
  icon.setAttribute("aria-hidden", "true");
  icon.innerHTML = opts.icon;

  const main = document.createElement("div");
  main.className = "chat-task-row-main";
  const name = document.createElement(opts.onOpen ? "button" : "span");
  name.className = "chat-schedules-title-btn";
  name.textContent = opts.name;
  if (name instanceof HTMLButtonElement) name.type = "button";
  main.append(name);
  if (opts.isNew) {
    const dot = document.createElement("span");
    dot.className = "chat-learned-dot";
    dot.setAttribute("role", "img");
    dot.setAttribute("aria-label", t("chat.learnedNew"));
    main.append(dot);
  }
  const steps = document.createElement("span");
  const failed = note?.slug === opts.slug ? note.text : "";
  steps.className = failed ? "chat-task-row-note is-error" : "chat-skill-flat-sub";
  steps.textContent = failed || opts.steps;
  steps.title = steps.textContent;
  main.append(steps);

  const action = document.createElement("span");
  action.className = "chat-task-row-action";
  action.append(...opts.actions);
  row.append(icon, main, action);

  if (opts.onOpen) {
    const open = opts.onOpen;
    row.addEventListener("click", (event) => {
      const btn = (event.target as HTMLElement).closest("button");
      if (btn && btn !== name) return;
      open();
    });
  }
  return row;
}

function draftRow(item: ComputerSkillDraftItem, zh: boolean): HTMLElement {
  const keep = textBtn(t("chat.learnedKeep"), (btn) => {
    btn.disabled = true;
    note = null;
    void computerSaveSkillDraft(item.app)
      .then(() => {
        addKeys(DISMISSED_KEY, [draftKey(item)]);
        return refreshLearned();
      })
      .catch(() => {
        note = { slug: item.slug, text: t("chat.computerHintsSaveSkillFailed") };
        paintLearned();
      });
  });
  keep.title = t("chat.proactiveSkillSafety");
  return learnedRow({
    slug: item.slug,
    icon: ICON_SPARK,
    name: skillAppName(item.app),
    steps: humanizeSkillSteps(item.preview, zh),
    isNew: freshNow.has(draftKey(item)),
    actions: [
      keep,
      iconBtn(ICON_CLOSE, t("chat.learnedHide"), () => {
        addKeys(DISMISSED_KEY, [draftKey(item)]);
        paintLearned();
      }),
    ],
  });
}

function runSkill(item: SavedComputerSkillItem, params: string[]): void {
  const now = new Date();
  const planId = `learned-plan-${now.getTime()}`;
  const suffix = params.length ? ` 本次参数：${params.join("，")}。` : "";
  const spec: TaskSpec = {
    id: `learned-skill-${item.slug}-${now.getTime()}`,
    title: skillAppName(item.title),
    mode: "plan",
    prompt: `按工作区里已保存的技能「${item.slug}」（${item.title}）执行这套常用操作。${suffix}遇到高风险步骤先征得我同意。`,
    schedule: {
      kind: "once",
      freq: "once",
      hhmm: `${String(now.getHours()).padStart(2, "0")}:${String(now.getMinutes()).padStart(2, "0")}`,
      weekdays: "",
      tz: Intl.DateTimeFormat().resolvedOptions().timeZone || "Asia/Shanghai",
    },
    target: { clientId: "", projectName: null, runtime: null },
    gate: { kind: "none" },
    permission: "write_with_backup",
    notify: { enabled: false, channel: "none", respectQuietHours: false },
    sourcePlanId: planId,
  };
  const plan: DailyPlan = {
    planId,
    date: now.toISOString().slice(0, 10),
    clientId: "",
    computerName: "",
    projectName: null,
    status: "decided",
    createdAtMs: now.getTime(),
    expiresAtMs: now.getTime() + 3600_000,
    proposals: [],
    approvedIds: [],
    rejectedIds: [],
  };
  // Loaded on demand: the page modules import this one.
  void Promise.all([import("./proactive-ui"), import("./roles-ui")]).then(async ([ui, roles]) => {
    const ok = await ui.planCardDeps().onApproved([spec], plan);
    if (ok) {
      roles.applyAssistantTab("tasks");
      return;
    }
    note = { slug: item.slug, text: t("chat.proposalStartFailed") };
    paintLearned();
  });
}

function savedDetail(item: SavedComputerSkillItem, inputs: Map<string, HTMLInputElement>, zh: boolean): HTMLElement {
  const detail = document.createElement("div");
  detail.className = "chat-learned-skill-detail";
  if (item.params.length) {
    const wrap = document.createElement("div");
    wrap.className = "chat-learned-skill-params";
    for (const param of item.params) {
      const label = document.createElement("label");
      label.className = "chat-learned-skill-param-field";
      const name = document.createElement("span");
      name.textContent = param;
      const input = document.createElement("input");
      input.type = "text";
      input.placeholder = t("chat.learnedOptional");
      inputs.set(param, input);
      label.append(name, input);
      wrap.append(label);
    }
    detail.append(wrap);
  }
  if (item.steps.length) {
    const list = document.createElement("ol");
    list.className = "chat-learned-skill-steps";
    for (const step of item.steps) {
      const li = document.createElement("li");
      li.textContent = humanizeSkillSteps(step, zh);
      list.append(li);
    }
    detail.append(list);
  } else {
    const empty = document.createElement("p");
    empty.className = "chat-learned-skill-detail-intro";
    empty.textContent = t("chat.proactiveLearnedEmptySteps");
    detail.append(empty);
  }
  if (item.shortcuts.length) {
    const wrap = document.createElement("div");
    wrap.className = "chat-learned-skill-shortcuts";
    const label = document.createElement("span");
    label.className = "chat-learned-skill-shortcuts-label";
    label.textContent = t("chat.proactiveLearnedShortcuts");
    wrap.append(label);
    for (const shortcut of item.shortcuts) {
      const kbd = document.createElement("kbd");
      kbd.textContent = shortcut;
      wrap.append(kbd);
    }
    detail.append(wrap);
  }
  return detail;
}

function savedRow(item: SavedComputerSkillItem, zh: boolean): HTMLElement[] {
  const inputs = new Map<string, HTMLInputElement>();
  const opened = openSlug === item.slug;
  const row = learnedRow({
    slug: item.slug,
    icon: ICON_KEPT,
    name: skillAppName(item.title),
    steps: humanizeSkillSteps(item.preview, zh),
    actions: [
      textBtn(t("chat.proactiveLearnedTry"), (btn) => {
        btn.disabled = true;
        note = null;
        runSkill(
          item,
          [...inputs].flatMap(([key, input]) => (input.value.trim() ? [`${key}=${input.value.trim()}`] : [])),
        );
      }),
      iconBtn(ICON_DELETE, t("chat.proactiveLearnedDelete"), (btn) => {
        btn.disabled = true;
        note = null;
        void computerDeleteSavedSkill(item.slug)
          .then(() => refreshLearned())
          .catch(() => {
            note = { slug: item.slug, text: t("chat.proactiveLearnedDeleteFailed") };
            paintLearned();
          });
      }),
    ],
    onOpen: () => {
      openSlug = opened ? null : item.slug;
      paintLearned();
    },
  });
  row.classList.toggle("is-selected", opened);
  return opened ? [row, savedDetail(item, inputs, zh)] : [row];
}

export function paintLearned(): void {
  const items = visibleDrafts();
  if (isOpen()) {
    const viewed = readKeys(VIEWED_KEY);
    const unseen = items.map(draftKey).filter((key) => !viewed.has(key));
    for (const key of unseen) freshNow.add(key);
    addKeys(VIEWED_KEY, unseen);
  } else {
    freshNow = new Set();
    note = null;
  }
  const viewed = readKeys(VIEWED_KEY);
  const tabDot = document.querySelector<HTMLElement>("#chat-learned-tab-dot");
  if (tabDot) tabDot.hidden = !items.some((item) => !viewed.has(draftKey(item)));

  const list = document.querySelector<HTMLElement>("#chat-learned-list");
  const empty = document.querySelector<HTMLElement>("#chat-learned-empty");
  const hint = document.querySelector<HTMLElement>("#chat-learned-hint");
  if (!list) return;
  const zh = getLocale() !== "en";
  list.replaceChildren(
    ...items.map((item) => draftRow(item, zh)),
    ...saved.flatMap((item) => savedRow(item, zh)),
  );
  const none = list.children.length === 0;
  if (empty) empty.hidden = !none;
  if (hint) hint.hidden = none;
}

export async function refreshLearned(): Promise<void> {
  const seq = ++loadSeq;
  const [nextDrafts, nextSaved] = await Promise.all([
    computerListSkillDrafts().catch(() => [] as ComputerSkillDraftItem[]),
    computerListSavedSkills().catch(() => [] as SavedComputerSkillItem[]),
  ]);
  if (seq !== loadSeq) return;
  drafts = nextDrafts;
  saved = nextSaved;
  paintLearned();
}
