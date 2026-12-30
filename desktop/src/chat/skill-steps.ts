/** Turn recorded desktop steps ("key:cmd+f -> type") into words a beginner knows. */

const PLAIN: Record<string, [string, string]> = {
  type: ["输入文字", "Type text"],
  click: ["点一下", "Click"],
  double_click: ["双击", "Double-click"],
  doubleclick: ["双击", "Double-click"],
  right_click: ["右键点击", "Right-click"],
  rightclick: ["右键点击", "Right-click"],
  scroll: ["滚动页面", "Scroll"],
  open: ["打开软件", "Open app"],
  paste: ["粘贴内容", "Paste"],
  copy: ["复制内容", "Copy"],
  "key:cmd+v": ["粘贴内容", "Paste"],
  "key:ctrl+v": ["粘贴内容", "Paste"],
  "key:cmd+c": ["复制内容", "Copy"],
  "key:ctrl+c": ["复制内容", "Copy"],
  "key:return": ["按回车", "Press Enter"],
  "key:enter": ["按回车", "Press Enter"],
  "key:tab": ["按 Tab 切换", "Press Tab"],
  "key:escape": ["按 Esc 取消", "Press Esc"],
  "key:esc": ["按 Esc 取消", "Press Esc"],
  "key:backspace": ["删除文字", "Delete"],
  "key:delete": ["删除文字", "Delete"],
};

function humanizeStep(token: string, zh: boolean): string {
  const raw = token.trim();
  const known = PLAIN[raw.toLowerCase()];
  if (known) return known[zh ? 0 : 1];
  const colon = raw.indexOf(":");
  if (colon < 0) return raw;
  const kind = raw.slice(0, colon).toLowerCase();
  const value = raw.slice(colon + 1).trim();
  if (!value) return PLAIN[kind]?.[zh ? 0 : 1] ?? raw;
  switch (kind) {
    case "click":
      return zh ? `点「${value}」` : `Click “${value}”`;
    case "menu":
      return zh ? `选菜单「${value}」` : `Choose “${value}”`;
    case "open":
      return zh ? `打开「${value}」` : `Open “${value}”`;
    case "key":
    case "shortcut":
    case "hotkey":
      return zh ? `按 ${value}` : `Press ${value}`;
    case "type":
    case "scroll":
      return PLAIN[kind]![zh ? 0 : 1];
    default:
      return raw;
  }
}

export function humanizeSkillSteps(preview: string, zh: boolean): string {
  return preview
    .split(/\s*(?:->|→)\s*/)
    .map((part) => humanizeStep(part, zh))
    .filter(Boolean)
    .join(" → ");
}

/** "textedit 常用操作技能" is a file heading; the list only needs the app. */
export function skillAppName(name: string): string {
  const clean = name.replace(/\s*常用操作技能$/, "").trim() || name.trim();
  return /^[a-z]/.test(clean) ? clean[0]!.toUpperCase() + clean.slice(1) : clean;
}
