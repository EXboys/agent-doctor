import { t } from "./i18n";
import { readSkillDoc } from "./ipc";
import { renderMarkdown } from "./markdown";
import { runtimeLabel } from "./runtime-catalog";
import { SKILL_ASK } from "./skill-ask-zh";
import { mainHeadEl, resourcesState, skillsPanelEl } from "./resources-state";
import type { UnifiedSkillEntry } from "./resources-state";
import {
  appendSkillAgentChips,
  appendUnifiedSkillActions,
  entryFromLocalSkill,
  mallItemPriceMeta,
} from "./resources-skills";
import { paintSkillIcon } from "./skill-icon";
import { skillSourceLine } from "./skill-source";
import { paintVideoKeyForm } from "./video-key";

const detailEl = document.querySelector<HTMLElement>("#skill-detail");
const backEl = document.querySelector<HTMLButtonElement>("#skill-detail-back");
const iconEl = document.querySelector<HTMLElement>("#skill-detail-icon");
const nameEl = document.querySelector<HTMLElement>("#skill-detail-name");
const badgeEl = document.querySelector<HTMLElement>("#skill-detail-badge");
const versionEl = document.querySelector<HTMLElement>("#skill-detail-version");
const subEl = document.querySelector<HTMLElement>("#skill-detail-sub");
const descEl = document.querySelector<HTMLElement>("#skill-detail-desc");
const metaEl = document.querySelector<HTMLElement>("#skill-detail-meta");
const actionsEl = document.querySelector<HTMLElement>("#skill-detail-actions");
const askBlockEl = document.querySelector<HTMLElement>("#skill-detail-ask-block");
const askTextEl = document.querySelector<HTMLElement>("#skill-detail-ask-text");
const askCopyEl = document.querySelector<HTMLButtonElement>("#skill-detail-ask-copy");
const agentsBlockEl = document.querySelector<HTMLElement>("#skill-detail-agents-block");
const agentsEl = document.querySelector<HTMLElement>("#skill-detail-agents");
const agentsChipsEl = document.querySelector<HTMLElement>("#skill-detail-agents-chips");
const videoBlockEl = document.querySelector<HTMLElement>("#skill-detail-video-block");
const videoEl = document.querySelector<HTMLElement>("#skill-detail-video");
const docBlockEl = document.querySelector<HTMLElement>("#skill-detail-doc-block");
const docEl = document.querySelector<HTMLElement>("#skill-detail-doc");

let openEntry: UnifiedSkillEntry | null = null;
let docLoadSeq = 0;
let lastDocPath = "";
let copyResetTimer: number | null = null;

backEl?.addEventListener("click", () => closeSkillDetail());

askCopyEl?.addEventListener("click", () => {
  const prompt = askTextEl?.textContent?.trim();
  if (!prompt || !askCopyEl) return;
  void navigator.clipboard?.writeText(prompt).catch(() => {});
  askCopyEl.textContent = t("resources.detailAskCopied");
  if (copyResetTimer !== null) window.clearTimeout(copyResetTimer);
  copyResetTimer = window.setTimeout(() => {
    if (askCopyEl) askCopyEl.textContent = t("resources.detailAskCopy");
    copyResetTimer = null;
  }, 1600);
});

export function openSkillDetail(entry: UnifiedSkillEntry): void {
  openEntry = entry;
  resourcesState.openSkillKey = entry.key;
  lastDocPath = "";
  skillsPanelEl.classList.add("is-detail");
  mainHeadEl?.classList.add("is-skill-detail");
  if (detailEl) detailEl.hidden = false;
  skillsPanelEl.scrollTop = 0;
  paintDetail();
}

export function closeSkillDetail(): void {
  openEntry = null;
  resourcesState.openSkillKey = null;
  lastDocPath = "";
  docLoadSeq += 1;
  skillsPanelEl.classList.remove("is-detail");
  mainHeadEl?.classList.remove("is-skill-detail");
  if (detailEl) detailEl.hidden = true;
}

export function refreshOpenSkillDetail(): void {
  if (!openEntry?.skillId) return;
  const fresh = resourcesState.lastSkillsInventory?.skills.find(
    (skill) => skill.skill_id === openEntry?.skillId,
  );
  if (resourcesState.lastSkillsInventory && !fresh) {
    closeSkillDetail();
    return;
  }
  if (fresh) {
    openEntry = entryFromLocalSkill(fresh);
  }
  paintDetail();
}

function stripFrontmatterAndTitle(raw: string, skillName: string): string {
  let text = raw.replace(/^\uFEFF/, "").replace(/\r\n/g, "\n").trim();
  if (text.startsWith("---\n")) {
    const end = text.indexOf("\n---", 4);
    if (end !== -1) {
      text = text.slice(end + 4).trim();
    }
  }
  const headingMatch = text.match(/^#\s+([^\n]+)\n+/);
  if (headingMatch) {
    const heading = headingMatch[1].trim().toLowerCase();
    const target = skillName.trim().toLowerCase();
    if (heading === target || heading.includes(target) || target.includes(heading)) {
      text = text.slice(headingMatch[0].length).trim();
    }
  }
  return text;
}

function paintDoc(installedPath: string | null, storeOnly: boolean, skillName: string): void {
  if (!docBlockEl || !docEl) return;
  if (storeOnly || !installedPath) {
    lastDocPath = "";
    docLoadSeq += 1;
    docBlockEl.hidden = false;
    docEl.innerHTML = `<p class="skill-detail-doc-empty">${t(
      storeOnly ? "resources.detailStoreNote" : "resources.detailDocEmpty",
    )}</p>`;
    return;
  }
  if (lastDocPath === installedPath) return;
  lastDocPath = installedPath;
  const seq = ++docLoadSeq;
  docBlockEl.hidden = false;
  docEl.innerHTML = `<p class="skill-detail-doc-empty">${t("resources.detailDocLoading")}</p>`;
  void readSkillDoc(installedPath)
    .then((raw) => {
      if (seq !== docLoadSeq || !docEl || !docBlockEl) return;
      const body = stripFrontmatterAndTitle(raw, skillName);
      if (!body) {
        docEl.innerHTML = `<p class="skill-detail-doc-empty">${t("resources.detailDocEmpty")}</p>`;
        return;
      }
      docEl.innerHTML = renderMarkdown(body);
    })
    .catch(() => {
      if (seq !== docLoadSeq || !docEl) return;
      docEl.innerHTML = `<p class="skill-detail-doc-empty">${t("resources.detailDocEmpty")}</p>`;
    });
}

function paintDetail(): void {
  const entry = openEntry;
  if (!entry || !nameEl || !descEl || !agentsEl || !videoEl || !videoBlockEl) return;

  const skill = entry.skillId
    ? resourcesState.lastSkillsInventory?.skills.find((item) => item.skill_id === entry.skillId)
    : undefined;

  if (iconEl) {
    iconEl.className = "res-catalog-icon skill-detail-icon";
    iconEl.classList.add(
      entry.iconKind === "pack" ? "is-pack" : entry.iconKind === "mcp" ? "is-mcp" : "is-skill",
    );
    paintSkillIcon(iconEl, { category: entry.category, kind: entry.iconKind });
  }

  nameEl.textContent = entry.name;
  if (badgeEl) {
    badgeEl.textContent = entry.badgeLabel;
    badgeEl.hidden = !entry.badgeLabel;
  }

  const version = skill?.version?.trim() || entry.mallItem?.version?.trim() || "";
  if (versionEl) {
    const clean =
      version && version !== "0.0.0" && /\d/.test(version)
        ? version
        : "";
    versionEl.textContent = clean ? (clean.startsWith("v") ? clean : `v${clean}`) : "";
    versionEl.hidden = !clean;
  }

  if (subEl) {
    subEl.textContent = entry.sub;
    subEl.hidden = !entry.sub;
  }

  const lookupKey = entry.skillId || entry.key;
  const examplePrompt = SKILL_ASK[lookupKey] || SKILL_ASK[entry.sub] || "";
  const heroDesc = examplePrompt
    ? entry.description.replace(/\s*可以这样说[：:].*$/, "").trim()
    : entry.description;
  descEl.textContent = heroDesc;
  descEl.hidden = !heroDesc;

  if (metaEl) {
    const bits: string[] = [];
    if (skill) bits.push(skillSourceLine(skill));
    const author = entry.mallItem?.author?.trim();
    if (author) bits.push(t("resources.detailAuthor", { author }));
    const downloads = entry.mallItem?.downloads ?? skill?.download_count ?? null;
    if (downloads != null && downloads > 0) {
      bits.push(t("resources.detailDownloads", { count: downloads.toLocaleString() }));
    }
    if (entry.mallItem && entry.storeOnly) {
      const price = mallItemPriceMeta(entry.mallItem);
      if (price) bits.push(price);
    }
    metaEl.replaceChildren();
    for (const bit of bits) {
      const span = document.createElement("span");
      span.className = "skill-detail-meta-item";
      span.textContent = bit;
      metaEl.appendChild(span);
    }
    metaEl.hidden = bits.length === 0;
  }

  if (actionsEl) {
    actionsEl.replaceChildren();
    appendUnifiedSkillActions(actionsEl, entry);
  }

  if (askBlockEl && askTextEl) {
    askBlockEl.hidden = !examplePrompt;
    askTextEl.textContent = examplePrompt;
    if (askCopyEl) askCopyEl.textContent = t("resources.detailAskCopy");
  }

  const agents = entry.agents ?? [];
  const mounted = agents.filter((agent) => agent.mounted);
  if (agentsBlockEl && agentsChipsEl) {
    const showAgents = !entry.storeOnly && agents.length > 0;
    agentsBlockEl.hidden = !showAgents;
    if (showAgents) {
      agentsEl.textContent =
        mounted.length === 0
          ? t("resources.detailNotOnAgents")
          : t("resources.detailOnAgents", {
              list: mounted.map((agent) => runtimeLabel(agent.runtime)).join("、"),
            });
      agentsChipsEl.replaceChildren();
      appendSkillAgentChips(agentsChipsEl, entry);
    }
  }

  const needsVideo = Boolean(skill?.needs_video);
  videoBlockEl.hidden = !needsVideo;
  if (needsVideo) {
    void paintVideoKeyForm(videoEl, {});
  } else {
    videoEl.replaceChildren();
  }

  paintDoc(skill?.installed_path ?? null, entry.storeOnly, entry.name);
}
