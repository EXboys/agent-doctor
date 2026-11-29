import { promptRequestsBrowserMcp, type MentionRef } from "../ask-resources";

export type HandsBlock = "browser" | "computer" | "both";

/** Desktop apps a beginner names when they want this computer used. */
const DESKTOP_APPS = [
  "企业微信",
  "微信",
  "钉钉",
  "飞书",
  "千牛",
  "备忘录",
  "访达",
  "短信",
  "日历",
  "邮件",
  "计算器",
  "WPS",
  "QQ",
];

function namesDesktopApp(text: string): boolean {
  return DESKTOP_APPS.some((name) => text.includes(name));
}

/** Asking to create a file or drawing, not to click inside another app. */
function asksToCreateFile(text: string): boolean {
  if (
    text.includes("直径") ||
    text.includes("画一个圆") ||
    text.includes("画个圆") ||
    text.includes("画圆")
  ) {
    return true;
  }
  const namesFile =
    text.includes("海报") ||
    text.includes("表格") ||
    text.includes("文档") ||
    text.includes("幻灯片") ||
    /pptx|docx|xlsx/i.test(text);
  if (!namesFile) return false;
  // "把这份表格发给微信里的张三" is sending an existing file, not creating one.
  const sendingToApp = namesDesktopApp(text) && /发给|发到|传给|发一条|发消息/.test(text);
  return !sendingToApp;
}

function asksToUseBrowser(text: string): boolean {
  return text.includes("浏览器") || text.includes("网页") || text.includes("网站");
}

/** Asking a question or reporting a bug ("微信怎么打开", "微信打不开"), not asking to click. */
function asksHowOrBroken(text: string): boolean {
  return /怎么(打开|启动|发|用|开)|如何(打开|启动|发|用)|为什么.*(打不开|闪退|连不上)|打不开|启动不了/.test(
    text,
  );
}

/** Open, send, switch, click, fill, or look — together with an app name. */
function operateVerb(text: string): boolean {
  return /打开(?!不)|启动(?!不)|发给|发到|传给|发一条|发消息|发个|发段|发句|发微信|发短信|发邮件|发QQ|发钉钉|发企业微信|发飞书|回复|回这句|回一句|回个|切到|切换|回到|点一下|点击|粘贴|复制到|看一下|看看|看下|填一下|输入框/.test(
    text,
  );
}

/** A click or a field in whatever app is already in front. */
function currentWindowVerb(text: string): boolean {
  return /点一下|按一下|填一下|这个窗口|当前窗口/.test(text);
}

/** The sentence is asking to click other apps on this computer. */
export function promptRequestsComputerUse(text: string): boolean {
  const lower = text.toLowerCase();
  if (lower.includes("computer use")) return true;
  if (
    text.includes("操作这台电脑") ||
    text.includes("操作电脑") ||
    text.includes("控制这台电脑") ||
    text.includes("控制电脑") ||
    text.includes("千牛")
  ) {
    return true;
  }
  if (asksHowOrBroken(text)) return false;
  if (asksToCreateFile(text)) return false;
  if (namesDesktopApp(text) && operateVerb(text)) return true;
  if (asksToUseBrowser(text)) return false;
  return currentWindowVerb(text);
}

/**
 * Which closed switch this sentence needs.
 * `browserOn` / `computerOn` are the settings switches.
 */
function mentionsBrowser(mentions: MentionRef[]): boolean {
  return mentions.some((item) => item.kind === "mcp" && item.id.toLowerCase().includes("browser"));
}

export function handsBlockForText(
  text: string,
  browserOn: boolean,
  computerOn: boolean,
  mentions: MentionRef[] = [],
): HandsBlock | null {
  const browser = !browserOn && (promptRequestsBrowserMcp(text) || mentionsBrowser(mentions));
  const computer = promptRequestsComputerUse(text) && !computerOn;
  if (browser && computer) return "both";
  if (browser) return "browser";
  if (computer) return "computer";
  return null;
}
