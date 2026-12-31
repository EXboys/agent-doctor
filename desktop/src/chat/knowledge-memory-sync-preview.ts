import type { AgentMemorySyncPreview, AgentMemorySyncResult } from "../ipc";
import { formatActionLabel } from "./knowledge-memory-sync-model";

function h<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className?: string,
  text?: string,
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

export function renderPreviewPanel(
  preview: AgentMemorySyncPreview,
  applyBusy: boolean,
  zh: boolean,
  confirmSync: () => Promise<void>,
  onCancel: () => void,
): HTMLElement {
  const panel = h("section", "kb-mem-preview");
  const head = h("div", "kb-mem-preview-head");
  head.append(h("h3", "", zh ? "同步预览（确认后才会写入）" : "Sync Preview (Confirm before writing)"));
  head.append(
    h(
      "p",
      "kb-mem-preview-note",
      zh
        ? "写入前会自动备份原文件至 " + preview.backupRootHint
        : "Existing files are backed up automatically to " + preview.backupRootHint + " before writing.",
    ),
  );
  panel.append(head);

  for (const target of preview.targets) {
    const item = h("div", "kb-mem-preview-target");
    const row = h("div", "kb-mem-preview-target-head");
    row.append(h("strong", "", target.label));
    row.append(h("span", "kb-mem-action is-" + target.action, formatActionLabel(target.action, zh)));
    item.append(row);
    item.append(h("code", "kb-mem-path", target.targetPath));

    if (target.diffLines.length > 0) {
      const diffBox = h("pre", "kb-mem-diff");
      for (const line of target.diffLines) {
        const prefix = line.kind === "add" ? "+ " : line.kind === "remove" ? "- " : "  ";
        diffBox.append(h("span", "kb-mem-diff-line is-" + line.kind, prefix + line.text + "\n"));
      }
      item.append(diffBox);
    }
    panel.append(item);
  }

  const foot = h("div", "kb-mem-preview-foot");
  const cancelBtn = h("button", "kb-mem-btn", zh ? "取消" : "Cancel");
  cancelBtn.type = "button";
  cancelBtn.disabled = applyBusy;
  cancelBtn.addEventListener("click", onCancel);
  foot.append(cancelBtn);

  const confirmBtn = h(
    "button",
    "kb-mem-btn is-primary",
    applyBusy ? (zh ? "正在同步…" : "Syncing…") : zh ? "确认同步" : "Confirm Sync",
  );
  confirmBtn.type = "button";
  confirmBtn.disabled = !preview.hasChanges || applyBusy;
  confirmBtn.addEventListener("click", () => void confirmSync());
  foot.append(confirmBtn);

  panel.append(foot);
  return panel;
}

export function renderResultBanner(
  result: AgentMemorySyncResult,
  zh: boolean,
  onDismiss: () => void,
): HTMLElement {
  const box = h("div", "kb-mem-banner is-ok");
  const changed = result.targets.filter((t) => t.action !== "alreadySynced");
  const backups = changed.map((t) => t.backupPath).filter((p): p is string => Boolean(p));
  const summary = zh
    ? "已完成同步：更新/新建 " + changed.length + " 个 Agent 记忆文件。"
    : "Sync complete: updated/created " + changed.length + " agent memory file(s).";
  const text = h("div", "kb-mem-banner-body");
  text.append(h("strong", "", summary));
  if (backups.length > 0) {
    text.append(
      h(
        "p",
        "kb-mem-banner-sub",
        (zh ? "已备份原文件：" : "Backups saved: ") + backups.join(" · "),
      ),
    );
  }
  box.append(text);
  const close = h("button", "kb-mem-btn", zh ? "知道了" : "Dismiss");
  close.type = "button";
  close.addEventListener("click", onDismiss);
  box.append(close);
  return box;
}
