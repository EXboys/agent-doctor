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
  skillDisplayDesc("find-skills", "Find Skills", "Find a skill for the current task.").includes("可以这样说"),
  "adds a sentence the user can paste",
);
assert(
  skillDisplayDesc("paid-skill", "标题润色", "把标题改得更清楚") === "把标题改得更清楚",
  "keeps an existing Chinese blurb",
);
assert(skillDisplayName("email-inbox-triage", "email-inbox-triage") === "收件箱分拣", "inbox title");
assert(skillDisplayName("himalaya", "himalaya") === "终端收发邮件", "himalaya title");
assert(skillDisplayName("linear", "linear") === "管理 Linear", "linear title");
assert(skillDisplayName("popular-web-designs", "popular-web-designs") === "大厂网页样式", "designs title");
assert(
  skillDisplayName("teams-meeting-pipeline", "teams-meeting-pipeline") === "Teams 会议纪要",
  "teams title",
);
assert(
  skillDisplayDesc(
    "email-inbox-triage",
    "email-inbox-triage",
    "Triage an inbox: prioritize threads, draft replies safely.",
  ).includes("可以这样说：看看今天哪些邮件要先回"),
  "inbox blurb includes the first sentence",
);
assert(
  skillDisplayDesc("yuanbao", "yuanbao", "Yuanbao (元宝) groups: @mention users, query info/members.").includes("元宝群"),
  "a few Chinese characters do not keep an English blurb",
);
assert(
  skillDisplayDesc(
    "post-deploy-verification",
    "post-deploy-verification",
    "改完量化交易代码后的强制验证清单，不做完不能收工",
  ).startsWith("改完量化交易代码后的强制验证清单，不做完不能收工"),
  "keeps a Chinese description that is already a sentence",
);

console.log("skill-title-zh ok");
