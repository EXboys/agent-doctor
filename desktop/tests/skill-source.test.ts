/**
 * Run from desktop/: node --import tsx tests/skill-source.test.ts
 */
import type { SkillInventoryItem } from "../src/types";

const storage = new Map<string, string>();
Object.defineProperty(globalThis, "localStorage", {
  configurable: true,
  writable: true,
  value: {
    getItem: (key: string) => storage.get(key) ?? null,
    setItem: (key: string, value: string) => {
      storage.set(key, value);
    },
    removeItem: (key: string) => {
      storage.delete(key);
    },
  },
});
Object.defineProperty(globalThis, "navigator", {
  configurable: true,
  writable: true,
  value: { language: "zh" },
});
Object.defineProperty(globalThis, "document", {
  configurable: true,
  writable: true,
  value: { documentElement: { lang: "zh" } },
});

function assert(cond: boolean, msg: string) {
  if (!cond) throw new Error(msg);
  console.log(`ok - ${msg}`);
}

const { setLocale } = await import("../src/i18n.ts");
await setLocale("zh");
const { skillSourceLine } = await import("../src/skill-source.ts");
const { skillMatchesScopeTab } = await import("../src/ask-resources.ts");

const skill = (extra: Partial<SkillInventoryItem> = {}): SkillInventoryItem => ({
  skill_id: "demo-skill",
  name: "demo-skill",
  version: "1",
  description: null,
  installed_path: "/tmp/demo-skill",
  agents: [{ runtime: "claude-code", scope: "user", path: "/tmp", mounted: true }],
  sources: [{ kind: "global", path: "/tmp/demo-skill" }],
  call_count: null,
  success_count: null,
  success_rate: null,
  first_success_rate: null,
  download_count: null,
  metrics_source: "local",
  ...extra,
});

const globalLine = skillSourceLine(skill());
assert(globalLine.includes("来自本机技能库"), "a computer skill says it comes from this computer");
assert(globalLine.includes("已挂到 Claude Code"), "the same line names the assistant that can use it");

const both = skill({
  sources: [
    { kind: "global", path: "/tmp/demo-skill" },
    { kind: "project", project: "客户方案", path: "/tmp/project/demo-skill" },
  ],
  override_project: "客户方案",
});
const bothLine = skillSourceLine(both);
assert(bothLine.includes("本机和项目「客户方案」都有"), "same-name copies say both places");
assert(bothLine.includes("这个项目用项目里的那份"), "the project copy is named as the one in use");

assert(skillMatchesScopeTab(both, "global", "客户方案", "claude-code"), "the global tab keeps the computer copy");
assert(skillMatchesScopeTab(both, "project", "客户方案", "claude-code"), "the project tab keeps the project copy");
assert(!skillMatchesScopeTab(skill(), "project", "客户方案", "claude-code"), "a computer-only skill stays off the project tab");
