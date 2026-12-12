/** Chinese titles for skill cards. Package files stay in their original language. */

import { INSTALLED_SKILL_ZH } from "./skill-title-zh-installed";
import { SKILL_ASK } from "./skill-ask-zh";

export type SkillZhCopy = { title: string; desc: string; name: string; ask?: string };

const CATALOG_SKILL_ZH: Record<string, SkillZhCopy> = {
  "find-skills": { title: "找技能", desc: "按你当前的需求自动找合适的技能，装完等于随身带了位技能导购", name: "Find Skills" },
  "agent-browser": { title: "浏览器代办", desc: "让 AI 打开浏览器替你查资料、点按钮、完成任务", name: "Agent Browser" },
  "skill-vetter": { title: "技能安全检查", desc: "安装技能前先做一次安全与质量体检", name: "Skill Vetter" },
  "self-improving-agent": { title: "越用越顺的助手", desc: "自我改进型助手：把你的反馈沉淀成行为准则，越用越顺手", name: "self-improving agent" },
  "wechat-auto-reply": { title: "微信自动回复", desc: "按联系人名字发一条微信，发出去之前可以对一下是不是这个人", name: "wechat-auto-reply" },
  "humanizer": { title: "英文去 AI 味", desc: "把 AI 味的英文改得更像真人写的", name: "Humanizer" },
  "humanizer-zh": { title: "中文去机器腔", desc: "中文版文风自然化，去机器腔", name: "humanizer-zh" },
  "短视频脚本创作": { title: "短视频口播脚本", desc: "按主题生成带钩子的短视频口播脚本", name: "短视频脚本创作" },
  "mermaid-diagram": { title: "文字转流程图", desc: "把文字描述直接转成流程图、时序图等图表", name: "Mermaid Diagram" },
  "mcporter": { title: "安装 MCP", desc: "MCP 服务器安装器，一条命令把 MCP 装进 Agent Doctor", name: "Mcporter" },
  "playwright-cli": { title: "命令行操作网页", desc: "用命令行驱动浏览器做自动化测试与抓取", name: "Playwright Cli" },
  "playwright-网页自动化工具": { title: "网页自动化", desc: "中文版网页自动化：点按、填表、截图、抓数据", name: "Playwright 网页自动化工具" },
  "openai-whisper": { title: "语音转文字", desc: "音频视频转文字，会议与口播稿整理利器", name: "Openai Whisper" },
  "current-local-whisper": { title: "本地语音转文字", desc: "本地 Whisper 语音转文字，不联网也稳", name: "current-local-whisper" },
  "video-frames": { title: "视频抽帧", desc: "视频抽帧：批量导出画面做封面或素材", name: "video-frames" },
  "tlvideodownloader": { title: "链接下载视频", desc: "粘贴视频链接即可解析下载", name: "tl_video_downloader" },
  "powerpoint-pptx": { title: "做 PPT 文件", desc: "创建与编辑 pptx 成品文件，不是只给大纲", name: "Powerpoint/PPTX" },
  "ppt-乔布斯风": { title: "乔布斯风演讲页", desc: "生成乔布斯风格的大字报演讲页", name: "PPT 乔布斯风" },
  "ppt-generator": { title: "一键生成 PPT", desc: "主题 → 结构 → 整套 PPT，一键生成", name: "PPT Generator" },
  "excel-xlsx": { title: "处理 Excel 表格", desc: "读写与处理 xlsx 表格，公式、透视都能安排", name: "Excel/XLSX" },
  "word-docx": { title: "处理 Word 文档", desc: "生成与编辑 docx 文档", name: "Word/DOCX" },
  "nano-pdf": { title: "处理 PDF", desc: "PDF 生成与处理，轻量够用", name: "Nano Pdf" },
  "pdf-extract": { title: "从 PDF 抽内容", desc: "从 PDF 里抽取文本与表格数据", name: "Pdf Extract" },
  "data-analysis": { title: "数据分析作图", desc: "丢文件给 AI 做数据分析与可视化图表", name: "Data Analysis" },
  "stock-analysis": { title: "股票分析", desc: "行情数据拉取与股票分析", name: "Stock Analysis" },
  "微信公众号文章爬虫": { title: "抓公众号文章", desc: "批量抓公众号文章正文做素材库", name: "微信公众号文章爬虫" },
  "ux-ui": { title: "界面设计建议", desc: "UX/UI 专家：界面评审、交互建议、设计规范", name: "UX UI" },
  "diagram-generator": { title: "画架构示意图", desc: "生成手绘风示意图与架构图", name: "diagram-generator" },
  "frontend-design": { title: "做前端页面", desc: "高保真前端页面设计与实现", name: "Frontend Design" },
  "朋友圈海报制作器": { title: "朋友圈海报", desc: "把活动、产品和优惠做成能发到朋友圈的海报", name: "朋友圈海报制作器" },
  "cad-editor": { title: "一句话画图纸", desc: "用一句话画线、圆和矩形，直接写出图纸文件", name: "CAD Editor" },
  "markdown-converter": { title: "转成 Markdown", desc: "网页 / 文档转干净的 Markdown", name: "Markdown Converter" },
  "aihot": { title: "今日 AI 热榜", desc: "聚合各平台 AI 热榜，快速掌握今天在聊什么", name: "Aihot" },
  "web-search": { title: "联网搜索", desc: "联网搜索并汇总资料", name: "Web Search" },
  "deep-research-pro": { title: "深度研究报告", desc: "深度研究：多轮检索后给出带引用的报告", name: "deep research pro" },
  "geo-content-optimizer": { title: "让内容被 AI 引用", desc: "长尾关键词优化改写，让内容更容易被 AI 引用", name: "GEO Content Optimizer" },
  "seo-writer": { title: "搜索引擎写作", desc: "面向搜索引擎的写作优化（关键段落、图片、结构化数据）", name: "SEO Writer" },
};

/** Catalog copy wins when an id exists in both lists. */
export const SKILL_ZH_BY_ID: Record<string, SkillZhCopy> = { ...INSTALLED_SKILL_ZH };
for (const [id, copy] of Object.entries(CATALOG_SKILL_ZH)) {
  SKILL_ZH_BY_ID[id] = copy;
  const alias = copy.name.trim();
  if (alias && alias !== id && !SKILL_ZH_BY_ID[alias]) SKILL_ZH_BY_ID[alias] = copy;
}
for (const [id, copy] of Object.entries(INSTALLED_SKILL_ZH)) {
  const alias = copy.name.trim();
  if (alias && alias !== id && !SKILL_ZH_BY_ID[alias]) SKILL_ZH_BY_ID[alias] = copy;
}

const BY_NAME: Record<string, SkillZhCopy> = {};
for (const copy of Object.values(SKILL_ZH_BY_ID)) BY_NAME[copy.name] = copy;

const HAN = /\p{Script=Han}/u;
const HAN_ALL = /\p{Script=Han}/gu;

function hasHan(text: string): boolean {
  return HAN.test(text);
}

/** A parenthetical word like 元宝 does not count as a Chinese description. */
function isChineseCopy(text: string): boolean {
  const han = text.match(HAN_ALL)?.length ?? 0;
  return han >= 8;
}

function known(id: string, name: string): SkillZhCopy | undefined {
  return SKILL_ZH_BY_ID[id] || BY_NAME[name.trim()];
}

function askFor(id: string, name: string): string {
  return SKILL_ASK[id] || SKILL_ASK[name.trim()] || known(id, name)?.ask || "";
}

/** Keep the one-line blurb, and add a sentence the user can paste into chat. */
function withAsk(id: string, name: string, text: string): string {
  const ask = askFor(id, name);
  if (!ask || text.includes("可以这样说")) return text;
  if (!text) return `可以这样说：${ask}`;
  return `${text.replace(/。$/, "")}。可以这样说：${ask}`;
}

/** Card title. A Chinese catalog name wins; otherwise the bundled title. */
export function skillDisplayName(id: string, name: string, catalogName?: string | null): string {
  const catalog = catalogName?.trim() ?? "";
  if (catalog && hasHan(catalog)) return catalog;
  const titled = name.trim();
  if (titled && hasHan(titled)) return titled;
  return known(id, titled || catalog)?.title || titled || catalog || id;
}

/** Card description. Keep Chinese copy that is already present. */
export function skillDisplayDesc(
  id: string,
  name: string,
  current?: string | null,
  catalogDesc?: string | null,
): string {
  const catalog = catalogDesc?.trim() ?? "";
  if (catalog && isChineseCopy(catalog)) return withAsk(id, name, catalog);
  const text = current?.trim() ?? "";
  if (text && isChineseCopy(text)) return withAsk(id, name, text);
  return withAsk(id, name, known(id, name)?.desc || text);
}
