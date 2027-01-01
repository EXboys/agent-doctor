/**
 * 设置页「最近屏幕记忆」卡片：让 AI 知道你最近 1–2 小时在看什么。
 * 纯文字记忆默认开启，画面查看默认关闭；与「操作这台电脑」分开授权；文案面向小白，不出现技术名词。
 */
import { listen } from "@tauri-apps/api/event";
import {
  desktopContextClearHistory,
  desktopContextGetStatus,
  desktopContextSetAllowVisual,
  desktopContextSetEnabled,
  desktopContextSetExcludeApps,
  desktopContextSetPaused,
  desktopContextSetRetention,
  type DesktopContextStatus,
} from "../ipc/desktop-context";

const $ = <T extends HTMLElement>(id: string) => document.querySelector<T>(`#${id}`);

let current: DesktopContextStatus | null = null;
let bound = false;

/** 给用户看的一句话状态。 */
export function describeDesktopContextStatus(status: DesktopContextStatus): string {
  const { prefs } = status;
  if (!status.supported) return "当前系统暂时无法自动读取窗口，你可以把内容发给我。";
  if (!prefs.enabled) return "未开启。开启后，助手才能参考你最近看过的内容。";
  if (prefs.paused) return `已暂停。暂停期间不记录，也不读取已记住的内容。已记住 ${status.snapshot_count} 条。`;
  if (!status.accessibility_trusted) return "待开启辅助功能权限，目前还没有在记录。开启权限后会自动开始：系统设置 → 隐私与安全性 → 辅助功能 → Agent Doctor。";
  const hours = prefs.retention_minutes <= 60 ? 1 : 2;
  return `正在记住最近 ${hours} 小时看过的内容，已记住 ${status.snapshot_count} 条。`;
}

function setFeedback(message: string | null): void {
  const el = $("chat-settings-dc-feedback");
  if (!el) return;
  el.textContent = message ?? "";
  el.hidden = !message;
}

function renderChips(apps: string[]): void {
  const chips = $("chat-settings-dc-chips");
  if (!chips) return;
  chips.replaceChildren();
  for (const app of apps) {
    const chip = document.createElement("span");
    chip.className = "chat-settings-chip";
    const label = document.createElement("span");
    label.textContent = app;
    const remove = document.createElement("button");
    remove.type = "button";
    remove.textContent = "×";
    remove.setAttribute("aria-label", `不再排除 ${app}`);
    remove.addEventListener("click", () => {
      const next = (current?.prefs.exclude_apps ?? []).filter((item) => item !== app);
      void run(() => desktopContextSetExcludeApps(next));
    });
    chip.append(label, remove);
    chips.append(chip);
  }
}

export function renderDesktopContextStatus(status: DesktopContextStatus): void {
  current = status;
  const { prefs } = status;
  const enabled = $("chat-settings-dc-enabled") as HTMLInputElement | null;
  if (enabled) {
    enabled.checked = prefs.enabled;
    enabled.disabled = !status.supported;
  }
  const summary = $("chat-settings-dc-status");
  if (summary) summary.textContent = describeDesktopContextStatus(status);

  const details = $("chat-settings-dc-details");
  if (details) details.hidden = !prefs.enabled;

  const pause = $<HTMLButtonElement>("chat-settings-dc-pause");
  if (pause) pause.textContent = prefs.paused ? "恢复记录" : "暂停记录";

  for (const btn of document.querySelectorAll<HTMLButtonElement>("[data-dc-retention]")) {
    const on = Number(btn.dataset.dcRetention) === (prefs.retention_minutes <= 60 ? 60 : 120);
    btn.classList.toggle("is-on", on);
    btn.setAttribute("aria-selected", on ? "true" : "false");
  }
  const visual = $("chat-settings-dc-visual") as HTMLInputElement | null;
  if (visual) visual.checked = prefs.allow_visual;
  renderChips(prefs.exclude_apps);
}

async function run(action: () => Promise<DesktopContextStatus>): Promise<void> {
  setFeedback(null);
  try {
    renderDesktopContextStatus(await action());
  } catch (error) {
    setFeedback(typeof error === "string" ? error : "保存失败，请再试一次。");
    await syncDesktopContextSettings();
  }
}

export async function syncDesktopContextSettings(): Promise<void> {
  if (!$("chat-settings-dc-enabled")) return;
  try {
    renderDesktopContextStatus(await desktopContextGetStatus());
  } catch {
    const summary = $("chat-settings-dc-status");
    if (summary) summary.textContent = "暂时读不到状态，请稍后再试。";
  }
}

function addExcludedApp(): void {
  const input = $<HTMLInputElement>("chat-settings-dc-input");
  const name = input?.value.trim() ?? "";
  if (!name) return;
  const existing = current?.prefs.exclude_apps ?? [];
  if (existing.some((item) => item.toLowerCase() === name.toLowerCase())) {
    if (input) input.value = "";
    return;
  }
  void run(() => desktopContextSetExcludeApps([...existing, name])).then(() => {
    if (input) input.value = "";
  });
}

export function bindDesktopContextSettings(): void {
  if (bound || !$("chat-settings-dc-enabled")) return;
  bound = true;

  $("chat-settings-dc-enabled")?.addEventListener("change", (event) => {
    const checked = Boolean((event.currentTarget as HTMLInputElement).checked);
    void run(() => desktopContextSetEnabled(checked));
  });
  $("chat-settings-dc-pause")?.addEventListener("click", () => {
    const paused = !(current?.prefs.paused ?? false);
    void run(() => desktopContextSetPaused(paused));
  });
  for (const btn of document.querySelectorAll<HTMLButtonElement>("[data-dc-retention]")) {
    btn.addEventListener("click", () => {
      void run(() => desktopContextSetRetention(Number(btn.dataset.dcRetention) || 120));
    });
  }
  $("chat-settings-dc-visual")?.addEventListener("change", (event) => {
    const checked = Boolean((event.currentTarget as HTMLInputElement).checked);
    void run(() => desktopContextSetAllowVisual(checked));
  });
  $("chat-settings-dc-add")?.addEventListener("click", addExcludedApp);
  $("chat-settings-dc-input")?.addEventListener("keydown", (event) => {
    if ((event as KeyboardEvent).key === "Enter") {
      event.preventDefault();
      addExcludedApp();
    }
  });
  $("chat-settings-dc-clear")?.addEventListener("click", () => {
    void run(() => desktopContextClearHistory()).then(() => {
      if (current) setFeedback("已清空最近记住的内容。");
    });
  });

  // 设置页每次打开或切回窗口时会派发该事件；托盘里暂停/恢复后也会通知前端。
  document.addEventListener("chat-settings-sync", () => void syncDesktopContextSettings());
  window.addEventListener("focus", () => void syncDesktopContextSettings());
  void listen("desktop-context-changed", () => void syncDesktopContextSettings()).catch(() => {});
  void syncDesktopContextSettings();
}
