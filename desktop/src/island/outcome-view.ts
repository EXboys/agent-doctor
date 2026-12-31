import { getLocale } from "../i18n";
import { islandOpenSession } from "../ipc";
import { t } from "../i18n";
import type { IslandFeedRow } from "./state";
import { ago, oneLine, paintIslandAvatar } from "./feed-view";
import { makeProjectPill } from "./backing";

export function renderOutcomeRow(row: IslandFeedRow): HTMLElement {
  const ok = row.outcome === "ok";
  const item = document.createElement("article");
  item.className = `island-row is-outcome ${ok ? "is-done" : "is-failed"}`;
  item.dataset.id = row.id;

  const head = document.createElement("div");
  head.className = "island-row-head";
  const avatar = paintIslandAvatar(row.runtime, row.agent);
  const copy = document.createElement("span");
  copy.className = "island-copy";
  const headline = document.createElement("span");
  headline.className = "island-headline";
  const title = document.createElement("span");
  title.className = "island-preview";
  title.textContent = row.agent;
  headline.append(title);
  const status = document.createElement("span");
  status.className = "island-sub";
  status.textContent = ok ? t("island.outcomeDone") : t("island.outcomeFailed");
  copy.append(headline, status);
  const summary = oneLine(row.spoken || row.preview, 96);
  if (summary) {
    const line = document.createElement("span");
    line.className = "island-sub island-sub-quiet";
    line.textContent = summary;
    copy.append(line);
  }
  const meta = document.createElement("span");
  meta.className = "island-meta";
  const projectPill = makeProjectPill(row.project);
  if (projectPill) meta.append(projectPill);
  const when = document.createElement("span");
  when.className = "island-when";
  when.textContent = ago(row.at);
  const badge = document.createElement("span");
  badge.className = "island-badge";
  badge.dataset.runtime = row.runtime;
  badge.textContent = row.badge;
  meta.append(when, badge);
  head.append(avatar, copy, meta);
  item.append(head);

  const open = document.createElement("button");
  open.type = "button";
  open.className = "island-outcome-open";
  open.textContent = t("island.openChat");
  open.title = getLocale() === "en" ? "Open this chat" : "打开该对话";
  open.addEventListener("click", (event) => {
    event.stopPropagation();
    void islandOpenSession(row.id).catch(() => {});
  });
  item.append(open);
  return item;
}