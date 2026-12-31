import { listen } from "@tauri-apps/api/event";
import { takePendingDockPrefill, type DockAskPrefillPayload } from "../ipc/dock";

export const DOCK_PREFILL_ASK_EVENT = "dock:prefill-ask";

export function formatWindowContextDraft(
  payload: Pick<DockAskPrefillPayload, "appName" | "windowTitle" | "selectedText">,
  zh: boolean,
): string {
  const app = payload.appName?.trim() ?? "";
  const title = payload.windowTitle?.trim() ?? "";
  const selected = payload.selectedText?.trim() ?? "";

  const headerParts = [app, title].filter(Boolean);
  const lines: string[] = [];
  if (headerParts.length > 0) {
    const label = zh ? "[当前窗口]" : "[Current window]";
    lines.push(`${label} ${headerParts.join(" — ")}`);
  }
  if (selected) {
    const quoted = selected
      .split(/\r?\n/)
      .map((line) => `> ${line}`)
      .join("\n");
    lines.push(quoted);
  }
  if (lines.length === 0) return "";
  return `${lines.join("\n")}\n\n`;
}

/**
 * Merge a prefill draft into the Ask composer without wiping existing user text.
 */
export function mergePrefillText(existing: string, draft: string): string {
  const cleanDraft = draft.trim();
  if (!cleanDraft) return existing;
  const cleanExisting = existing.trim();
  if (!cleanExisting) return draft;
  if (existing.includes(cleanDraft)) return existing;
  const sep = existing.endsWith("\n\n") ? "" : existing.endsWith("\n") ? "\n" : "\n\n";
  return `${existing}${sep}${draft}`;
}

export function formatScreenshotHint(hint: string | null | undefined, zh: boolean): string | null {
  const code = hint?.trim();
  if (!code) return null;
  if (code === "missing_screen_recording_permission") {
    return zh
      ? "已带入当前窗口信息；如需附带窗口截图，请在系统设置开启「屏幕录制」权限。"
      : "Window context attached; grant Screen Recording permission to include a window screenshot.";
  }
  if (code === "capture_failed") {
    return zh
      ? "已带入当前窗口信息（未能捕获窗口截图）。"
      : "Window context attached (window screenshot unavailable).";
  }
  return code;
}

export interface BindDockPrefillDeps<R extends string = string> {
  promptEl: HTMLTextAreaElement;
  isZh: () => boolean;
  isAskRuntime: (runtime: string | null | undefined) => runtime is R;
  ensureRuntimeSession: (runtime: R) => void;
  addAttachmentPaths: (paths: string[]) => void;
  setStatus: (text: string, tone?: "ok" | "warn" | "error" | "muted") => void;
}

export function bindDockPrefill<R extends string = string>(deps: BindDockPrefillDeps<R>): void {
  let lastAppliedId = 0;

  function applyPayload(payload: DockAskPrefillPayload | null | undefined): void {
    if (!payload) return;
    if (typeof payload.id === "number" && payload.id > 0) {
      if (payload.id <= lastAppliedId) return;
      lastAppliedId = payload.id;
    }

    if (payload.runtime && deps.isAskRuntime(payload.runtime)) {
      deps.ensureRuntimeSession(payload.runtime);
    }

    if (Array.isArray(payload.attachmentPaths) && payload.attachmentPaths.length > 0) {
      deps.addAttachmentPaths(payload.attachmentPaths);
    }

    const zh = deps.isZh();
    if (payload.source === "context") {
      const draft = formatWindowContextDraft(payload, zh);
      if (draft) {
        deps.promptEl.value = mergePrefillText(deps.promptEl.value, draft);
        deps.promptEl.dispatchEvent(new Event("input", { bubbles: true }));
      }
      const hint = formatScreenshotHint(payload.screenshotHint, zh);
      if (hint) {
        deps.setStatus(hint, "warn");
      } else if (!draft && payload.attachmentPaths.length === 0) {
        deps.setStatus(
          zh ? "未检测到可带入的外部窗口上下文。" : "No external window context detected.",
          "muted",
        );
      }
    }

    deps.promptEl.focus();
    const end = deps.promptEl.value.length;
    try {
      deps.promptEl.setSelectionRange(end, end);
    } catch {
      /* ignore selection errors on hidden textarea */
    }
  }

  void listen<DockAskPrefillPayload>(DOCK_PREFILL_ASK_EVENT, (event) => {
    applyPayload(event.payload);
  });

  void takePendingDockPrefill()
    .then((pending) => {
      if (pending) applyPayload(pending);
    })
    .catch(() => {});
}
