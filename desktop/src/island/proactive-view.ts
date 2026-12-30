import { RESULT_MS, detailEl, islandHooks, islandState } from "./state";
import type { IslandFeedRow } from "./state";
import type { IslandProactivePlan } from "./track";
import { t } from "../i18n";

export function parseFeedPayload(raw: string): {
  rows: IslandFeedRow[];
  proactivePlan: IslandProactivePlan | null;
} | null {
  const detail = raw.trim();
  if (!detail.startsWith("{")) return null;
  try {
    const data = JSON.parse(detail) as {
      v?: number;
      rows?: IslandFeedRow[];
      proactivePlan?: IslandProactivePlan;
    };
    if (data.v !== 1 || !Array.isArray(data.rows)) return null;
    const plan =
      data.proactivePlan &&
      typeof data.proactivePlan.planId === "string" &&
      Array.isArray(data.proactivePlan.proposals) &&
      data.proactivePlan.proposals.length > 0
        ? data.proactivePlan
        : null;
    return { rows: data.rows, proactivePlan: plan };
  } catch {
    return null;
  }
}

export function sendIslandProactiveDecision(
  plan: IslandProactivePlan,
  action: "approve" | "skip",
  proposalIds: string[],
): void {
  const text =
    action === "approve"
      ? t("island.proactiveStarted", { count: String(proposalIds.length) })
      : t("island.proactiveSkipped");
  islandState.proactiveResult = {
    planId: plan.planId,
    text,
    ok: action === "approve",
    until: Date.now() + RESULT_MS,
  };
  window.clearTimeout(islandState.proactiveResultTimer);
  islandState.proactiveResultTimer = window.setTimeout(() => {
    islandState.proactiveResult = null;
    islandState.feedSig = "";
    if (islandState.lastView) islandHooks.render(islandState.lastView);
  }, RESULT_MS);
  void import("@tauri-apps/api/event")
    .then(({ emit }) =>
      emit("island-proactive-decision", {
        planId: plan.planId,
        action,
        proposalIds,
      }),
    )
    .catch(() => {});
  islandState.feedSig = "";
  if (islandState.lastView) islandHooks.render(islandState.lastView);
}

export function openIslandSchedule(planId: string): void {
  void import("@tauri-apps/api/event")
    .then(({ emit }) => emit("island-open-schedule", { planId }))
    .catch(() => {});
}

export function renderProactivePlanCard(plan: IslandProactivePlan): HTMLElement {
  const card = document.createElement("section");
  card.className = "island-proactive-card";
  card.dataset.planId = plan.planId;

  const head = document.createElement("div");
  head.className = "island-proactive-head";
  const kicker = document.createElement("span");
  kicker.className = "island-proactive-kicker";
  const dot = document.createElement("span");
  dot.className = "island-proactive-dot";
  dot.setAttribute("aria-hidden", "true");
  kicker.append(dot, t("island.proactiveHeading"));
  head.append(kicker);
  const metaParts = [plan.projectName?.trim(), plan.date].filter(Boolean);
  if (metaParts.length > 0) {
    const meta = document.createElement("span");
    meta.className = "island-proactive-meta";
    meta.textContent = metaParts.join(" · ");
    head.append(meta);
  }
  card.append(head);

  if (islandState.proactiveResult && islandState.proactiveResult.planId === plan.planId && Date.now() < islandState.proactiveResult.until) {
    const line = document.createElement("p");
    line.className = "island-result";
    line.dataset.ok = String(islandState.proactiveResult.ok);
    line.setAttribute("role", "status");
    line.textContent = islandState.proactiveResult.text;
    card.append(line);
    return card;
  }

  const list = document.createElement("div");
  list.className = "island-proactive-list";
  const checks = new Map<string, HTMLInputElement>();
  const startBtn = document.createElement("button");
  startBtn.type = "button";
  startBtn.className = "island-proactive-start";

  const syncStart = () => {
    let n = 0;
    for (const box of checks.values()) if (box.checked) n += 1;
    startBtn.disabled = n === 0;
    startBtn.textContent =
      n > 0 ? t("island.proactiveStartCount", { count: String(n) }) : t("island.proactiveStart");
  };

  for (const proposal of plan.proposals) {
    const row = document.createElement("label");
    row.className = "island-proactive-item";
    const box = document.createElement("input");
    box.type = "checkbox";
    box.className = "island-proactive-check";
    box.checked = true;
    box.addEventListener("change", syncStart);
    checks.set(proposal.proposalId, box);

    const copy = document.createElement("span");
    copy.className = "island-proactive-copy";
    const title = document.createElement("span");
    title.className = "island-proactive-title";
    title.textContent = proposal.title;
    copy.append(title);

    const subParts: string[] = [];
    if (proposal.category && proposal.category !== "project") {
      const catLabel =
        proposal.category === "knowledge"
          ? t("chat.knowledge")
          : proposal.category === "memory"
            ? t("island.proactiveCatMemory")
            : t("chat.skillsTitle");
      subParts.push(catLabel);
    }
    if (proposal.hasDraft) subParts.push(t("island.proactiveDraft"));
    subParts.push(
      proposal.permission === "write_with_backup"
        ? t("chat.proactivePlanWriteBackup")
        : t("chat.proactivePlanReadonly"),
    );
    const sub = document.createElement("span");
    sub.className = "island-proactive-sub";
    sub.textContent = subParts.join(" · ");
    copy.append(sub);

    row.append(box, copy);
    list.append(row);
  }
  syncStart();
  card.append(list);

  const foot = document.createElement("div");
  foot.className = "island-proactive-foot";
  const skipBtn = document.createElement("button");
  skipBtn.type = "button";
  skipBtn.className = "island-proactive-skip";
  skipBtn.textContent = t("chat.proactivePlanSkip");
  skipBtn.addEventListener("click", (event) => {
    event.stopPropagation();
    sendIslandProactiveDecision(plan, "skip", []);
  });

  const detailBtn = document.createElement("button");
  detailBtn.type = "button";
  detailBtn.className = "island-proactive-detail";
  detailBtn.textContent = t("island.proactiveDetail");
  detailBtn.addEventListener("click", (event) => {
    event.stopPropagation();
    openIslandSchedule(plan.planId);
  });

  startBtn.addEventListener("click", (event) => {
    event.stopPropagation();
    const picked: string[] = [];
    for (const [id, box] of checks) if (box.checked) picked.push(id);
    if (picked.length === 0) return;
    sendIslandProactiveDecision(plan, "approve", picked);
  });

  foot.append(skipBtn, detailBtn, startBtn);
  card.append(foot);
  return card;
}

export function renderPlain(raw: string): void {
  if (!detailEl) return;
  const detail = raw.trim();
  const parts = detail.split("\u0001");
  const paired = parts.length > 1;
  const sent = paired ? parts[0].trim() : "";
  const spoken = paired ? parts.slice(1).join("\u0001").trim() : detail;
  const key = `plain\u0001${sent}\u0001${spoken}`;
  detailEl.hidden = !sent && !spoken;
  if (detailEl.dataset.shown === key) return;
  detailEl.dataset.shown = key;
  islandState.feedSig = "";
  detailEl.replaceChildren();
  if (sent) {
    const you = document.createElement("p");
    you.className = "island-sent-text";
    you.textContent = sent;
    detailEl.append(you);
  }
  if (spoken) {
    const reply = document.createElement("p");
    reply.className = "island-spoken-text";
    reply.textContent = spoken;
    detailEl.append(reply);
  }
}
