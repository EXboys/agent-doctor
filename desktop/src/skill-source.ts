import { t } from "./i18n";
import { runtimeLabel } from "./runtime-catalog";
import type { SkillInventoryItem } from "./types";

const ASSISTANT_NAMES: Record<string, string> = {
  "claude-code": "Claude Code",
  codex: "Codex",
  hermes: "Hermes",
  openclaw: "OpenClaw",
  "deepseek-harness": "DeepSeek",
  cursor: "Cursor",
  zcode: "ZCode",
  qoder: "Qoder",
  workbuddy: "WorkBuddy",
  pi: "Pi",
  antigravity: "Antigravity",
  doctor: "Agent Doctor",
};

function assistantName(runtime: string): string {
  return ASSISTANT_NAMES[runtime] ?? runtimeLabel(runtime);
}

/** Where this skill lives, and which assistants can actually use it. */
export function skillSourceLine(skill: SkillInventoryItem): string {
  const sources = skill.sources ?? [];
  const projects = [
    ...new Set(
      sources
        .filter((source) => source.kind === "project" && source.project)
        .map((source) => source.project as string),
    ),
  ];
  const hasGlobal = sources.some((source) => source.kind === "global");
  const mounted = skill.agents.filter((agent) => agent.mounted).map((agent) => assistantName(agent.runtime));
  const parts: string[] = [];
  if (hasGlobal && projects.length === 0) parts.push(t("resources.skillSourceGlobal"));
  else if (!hasGlobal && projects.length === 1) parts.push(t("resources.skillSourceProject", { name: projects[0] }));
  else if (!hasGlobal && projects.length > 1) parts.push(t("resources.skillSourceProjects", { names: projects.join("、") }));
  else if (hasGlobal && projects.length > 0) {
    parts.push(t("resources.skillSourceBoth", { name: skill.override_project || projects[0] }));
  } else if (sources.some((source) => source.kind === "agent")) {
    parts.push(t("resources.skillSourceAgent"));
  }
  if (mounted.length > 0) parts.push(t("resources.skillMountedOn", { list: mounted.join("、") }));
  else parts.push(t("resources.skillNotMounted"));
  return parts.join(" ");
}
