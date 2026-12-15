import { t } from "./i18n";
import { runtimeLabel } from "./runtime-catalog";
import { mainHeadEl, resourcesState, skillsPanelEl } from "./resources-state";
import type { UnifiedSkillEntry } from "./resources-state";
import { paintVideoKeyForm } from "./video-key";

const detailEl = document.querySelector<HTMLElement>("#skill-detail");
const backEl = document.querySelector<HTMLButtonElement>("#skill-detail-back");
const nameEl = document.querySelector<HTMLElement>("#skill-detail-name");
const descEl = document.querySelector<HTMLElement>("#skill-detail-desc");
const agentsEl = document.querySelector<HTMLElement>("#skill-detail-agents");
const videoBlockEl = document.querySelector<HTMLElement>("#skill-detail-video-block");
const videoEl = document.querySelector<HTMLElement>("#skill-detail-video");
const videoLeadEl = document.querySelector<HTMLElement>("#skill-detail-video-lead");

let openEntry: UnifiedSkillEntry | null = null;

backEl?.addEventListener("click", () => closeSkillDetail());

export function openSkillDetail(entry: UnifiedSkillEntry): void {
  openEntry = entry;
  resourcesState.openSkillKey = entry.key;
  skillsPanelEl.classList.add("is-detail");
  mainHeadEl?.classList.add("is-skill-detail");
  if (detailEl) detailEl.hidden = false;
  paintDetail();
}

export function closeSkillDetail(): void {
  openEntry = null;
  resourcesState.openSkillKey = null;
  skillsPanelEl.classList.remove("is-detail");
  mainHeadEl?.classList.remove("is-skill-detail");
  if (detailEl) detailEl.hidden = true;
}

export function refreshOpenSkillDetail(): void {
  if (!openEntry?.skillId) return;
  const still = resourcesState.lastSkillsInventory?.skills.some(
    (skill) => skill.skill_id === openEntry?.skillId,
  );
  if (resourcesState.lastSkillsInventory && !still) {
    closeSkillDetail();
    return;
  }
  paintDetail();
}

function paintDetail(): void {
  const entry = openEntry;
  if (!entry || !nameEl || !descEl || !agentsEl || !videoEl || !videoLeadEl || !videoBlockEl) return;
  nameEl.textContent = entry.name;
  descEl.textContent = entry.description;
  descEl.hidden = !entry.description;
  const mounted = (entry.agents ?? []).filter((agent) => agent.mounted);
  if (entry.storeOnly) {
    agentsEl.textContent = "";
    agentsEl.hidden = true;
  } else if (mounted.length === 0) {
    agentsEl.hidden = false;
    agentsEl.textContent = t("resources.detailNotOnAgents");
  } else {
    agentsEl.hidden = false;
    agentsEl.textContent = t("resources.detailOnAgents", {
      list: mounted.map((agent) => runtimeLabel(agent.runtime)).join("、"),
    });
  }

  const skill = entry.skillId
    ? resourcesState.lastSkillsInventory?.skills.find((item) => item.skill_id === entry.skillId)
    : undefined;
  const needsVideo = Boolean(skill?.needs_video);
  videoBlockEl.hidden = !needsVideo;
  if (needsVideo) {
    videoLeadEl.textContent = t("resources.videoLead");
    void paintVideoKeyForm(videoEl, { goProvider: true });
  } else {
    videoEl.replaceChildren();
  }
}
