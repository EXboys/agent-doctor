/**
 * Run from desktop/: node --import tsx tests/skill-title-zh.test.ts
 */

function assert(cond: boolean, msg: string) {
  if (!cond) throw new Error(msg);
}

const { skillDisplayDesc, skillDisplayName } = await import("../src/skill-title-zh.ts");

assert(skillDisplayName("find-skills", "Find Skills") === "找技能", "title by id");
assert(skillDisplayName("other", "Powerpoint/PPTX") === "做 PPT 文件", "title by package name");
assert(skillDisplayName("find-skills", "Find Skills", "找技能") === "找技能", "keeps a Chinese catalog name");
assert(
  skillDisplayName("paid-skill", "标题润色") === "标题润色",
  "leaves skills that are already Chinese",
);
assert(
  skillDisplayDesc("find-skills", "Find Skills", "Find a skill for the current task.").includes("技能"),
  "replaces an English blurb",
);
assert(
  skillDisplayDesc("paid-skill", "标题润色", "把标题改得更清楚") === "把标题改得更清楚",
  "keeps an existing Chinese blurb",
);

console.log("skill-title-zh ok");
