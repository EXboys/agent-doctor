/**
 * Detect when a user in the main chat asks to customize *this app's* UI
 * directly (e.g. "字体放大一点、换成暖色背景", "侧栏窄一点", "撤回界面修改").
 *
 * Strictly ignores coding/webpage/project requests so we never hijack normal
 * programming prompts.
 */

export type ChatUiCustomIntent =
  | { kind: "apply"; prompt: string }
  | { kind: "undo" }
  | { kind: "reset" };

const CODE_OR_WEB_CONTEXT =
  /\.(css|scss|less|html|tsx?|jsx?|vue|svelte)\b|网页|网站|前端|页面代码|组件|代码里|项目里|帮我写|写一个|实现一个|tailwind|react|vue|css\s*变量|怎么(改|调|换|设置)|如何(改|调|换|设置)|为什么/i;

const UNDO_UI_PATTERN =
  /^(请|帮我)?(撤回|撤销|退回|取消)(刚才|刚刚|上一步|这次|上次)?的?(界面|外观|主题|皮肤|配色|字体|侧栏|布局)(修改|定制|调整|改动)?[。！!？?]*$/;

const RESET_UI_PATTERN =
  /^(请|帮我)?(恢复|重置|还原)(到|为|成)?(官方)?默认(的)?(界面|外观|主题|皮肤|配色|布局)[。！!？?]*$|^(reset|restore)\s+(the\s+)?(app\s+|client\s+)?(ui|theme|appearance)(\s+to\s+default)?[.!?]*$/i;

const UI_TARGET =
  /界面|外观|皮肤|配色|强调色|主题色|侧栏|侧边栏|字体|字号|圆角|行距|松紧|气泡颜色|背景色|暖色背景|护眼绿|护眼色|护眼模式|深色主题|浅色主题|设置(页|里|中)(的)?(菜单|侧栏|栏目|条目|选项|一项)?|设置(的)?(菜单|侧栏|栏目|条目)|灵动岛|client\s+ui|app\s+(theme|appearance|font|sidebar|settings)|\bsidebar\b|\bisland\b|\bsettings\s+(menu|item|section|row|page|sidebar)s?\b/i;

const UI_ACTION =
  /换|改|调|设|变|放大|缩小|加粗|变大|变小|大一点|大一些|小一点|小一些|窄一点|窄一些|宽一点|宽一些|紧凑|宽松|适中|圆润|柔和|清爽|护眼|暖色|冷色|隐藏|藏起|不要显示|关掉显示|显示出来|重新显示|排到|放到|挪到|靠前|靠后|make|set|change|switch|wider|narrower|bigger|smaller|compact|spacious|warmer|darker|lighter|hide|show|reorder|move/i;

/**
 * Return a UI customization intent when the user's message clearly asks to
 * customize this desktop client itself. Returns `null` for normal chat turns.
 */
export function detectChatUiCustomIntent(
  rawText: string,
  opts?: { hasAttachments?: boolean; hasMentions?: boolean },
): ChatUiCustomIntent | null {
  if (opts?.hasAttachments || opts?.hasMentions) return null;
  const text = rawText.trim();
  if (!text || text.length > 160) return null;

  // Explicit slash shorthand always routes to UI customization.
  const slashMatch = text.match(/^\/(ui|界面)\s+(.+)$/i);
  if (slashMatch) {
    const body = (slashMatch[2] ?? "").trim();
    if (!body) return null;
    if (/^(undo|撤回|撤销)$/i.test(body)) return { kind: "undo" };
    if (/^(reset|default|默认|恢复默认|重置)$/i.test(body)) return { kind: "reset" };
    return { kind: "apply", prompt: body };
  }

  if (CODE_OR_WEB_CONTEXT.test(text)) return null;
  if (UNDO_UI_PATTERN.test(text)) return { kind: "undo" };
  if (RESET_UI_PATTERN.test(text)) return { kind: "reset" };

  if (UI_TARGET.test(text) && UI_ACTION.test(text)) {
    return { kind: "apply", prompt: text };
  }
  return null;
}
