import { REPLY_MAX_HEIGHT, RESULT_MS, actionsEl, detailEl, errorEl, islandHooks, islandState, root } from "./state";
import type { IslandFeedRow, IslandOption, IslandQuestion } from "./state";
import { islandClaimKeyboard, islandSendText, islandSetHover, resolvePermissionSession } from "../ipc";
import { t } from "../i18n";
import type { IslandPending, IslandView } from "./track";
import { fitTextarea } from "../fit-textarea";
import { ago, oneLine, paintIslandAvatar, renderConversation, toggleRow } from "./feed-view";
import { doingText, planProgress, renderPlanCard } from "../plan";
import { permissionView } from "./permission";
import { makeProjectPill } from "./backing";

export function setHover(hovering: boolean, sticky = false): void {
  window.clearTimeout(islandState.hoverTimer);
  // The Windows chip opens on click, not hover. The resize that follows the
  // click reports a leave before the card is on screen, and that leave used
  // to cancel the click. Once the card is open, leaving still folds it.
  if (
    !hovering &&
    document.documentElement.classList.contains("is-status-chip") &&
    !root?.classList.contains("is-expanded")
  ) {
    return;
  }
  if (hovering) {
    if (islandState.pointerInside && !sticky) return;
    islandState.pointerInside = true;
    void islandSetHover(true, sticky).catch(() => {});
    return;
  }
  islandState.hoverTimer = window.setTimeout(() => {
    // A spurious leave during a row rebuild stays open while `:hover` still matches.
    if (pointerOverIsland()) return;
    const field = document.activeElement;
    const typing =
      (field instanceof HTMLInputElement || field instanceof HTMLTextAreaElement) &&
      field.value.trim() !== "";
    const keepOpen = typing || islandState.shot?.phase === "compose";
    if (!keepOpen && field instanceof HTMLElement) field.blur();
    islandState.pointerInside = false;
    void islandSetHover(false, keepOpen).catch(() => {});
  }, 180);
}

export function pointerOverIsland(): boolean {
  return Boolean(root?.matches(":hover"));
}

export function showSendResult(status: string): void {
  const field = actionsEl?.querySelector<HTMLInputElement | HTMLTextAreaElement>(".island-reply");
  if (status === "sent" || status === "queued") {
    if (field) {
      field.value = "";
      if (field instanceof HTMLTextAreaElement) fitReplyField(field);
      field.closest(".island-compose")?.classList.remove("is-ready");
    }
  }
  if (!errorEl) return;
  if (status === "sent") {
    errorEl.hidden = true;
    return;
  }
  errorEl.hidden = false;
  errorEl.classList.toggle("is-info", status === "queued");
  errorEl.textContent =
    status === "queued"
      ? t("island.queued")
      : status === "busy"
        ? t("island.busyOther")
        : t("island.failed");
}

export function showError(error: unknown): void {
  errorEl?.classList.remove("is-info");
  if (!errorEl) return;
  const raw = String(error);
  errorEl.hidden = false;
  errorEl.textContent = /no active ask session|already answered/i.test(raw)
    ? t("chat.permissionSessionGone")
    : t("island.failed");
}

export function resultText(pending: IslandPending, allow: boolean): { text: string; short: string } {
  if (pending.kind === "choice") {
    return allow
      ? { text: t("island.allowedResult"), short: t("island.allowedShort") }
      : { text: t("island.deniedResult"), short: t("island.deniedShort") };
  }
  return allow
    ? { text: t("island.answeredResult"), short: t("island.answeredShort") }
    : { text: t("island.skippedResult"), short: t("island.skippedShort") };
}

export function resultLine(): HTMLElement | null {
  if (!islandState.lastResult) return null;
  const line = document.createElement("p");
  line.className = "island-result";
  line.dataset.ok = String(islandState.lastResult.ok);
  line.setAttribute("role", "status");
  line.textContent = islandState.lastResult.text;
  return line;
}

export function showResult(pending: IslandPending, allow: boolean): void {
  const rowId = islandState.lastRows.find((row) => row.needsYou)?.id ?? "";
  islandState.lastResult = { rowId, ...resultText(pending, allow), ok: allow, until: Date.now() + RESULT_MS };
  const line = resultLine();
  if (actionsEl && line) actionsEl.replaceChildren(line);
  window.clearTimeout(islandState.resultTimer);
  islandState.resultTimer = window.setTimeout(() => {
    islandState.lastResult = null;
    islandState.feedSig = "";
    if (islandState.lastView) islandHooks.render(islandState.lastView);
  }, RESULT_MS);
}

export function appendResult(parent: HTMLElement, row: IslandFeedRow): void {
  if (!islandState.lastResult || islandState.lastResult.rowId !== row.id || Date.now() > islandState.lastResult.until) return;
  const line = resultLine();
  if (line) parent.append(line);
}

export async function resolve(pending: IslandPending, allow: boolean, text?: string): Promise<void> {
  if (islandState.sending || !actionsEl) return;
  islandState.sending = true;
  if (errorEl) errorEl.hidden = true;
  const controls = [
    ...actionsEl.querySelectorAll<HTMLButtonElement | HTMLInputElement | HTMLTextAreaElement>(
      "button, input, textarea",
    ),
  ];
  controls.forEach((el) => {
    el.disabled = true;
  });
  try {
    await resolvePermissionSession({
      sessionId: pending.sessionId,
      requestId: pending.requestId,
      allow,
      text: text ?? null,
    });
    showResult(pending, allow);
  } catch (error) {
    islandState.sending = false;
    controls.forEach((el) => {
      el.disabled = false;
    });
    showError(error);
  }
}

export function questionsOf(pending: IslandPending): IslandQuestion[] {
  const raw = pending.inputJson?.trim();
  if (!raw) return [];
  try {
    const value = JSON.parse(raw) as { questions?: unknown };
    if (!Array.isArray(value.questions)) return [];
    const questions: IslandQuestion[] = [];
    for (const item of value.questions) {
      if (!item || typeof item !== "object") continue;
      const record = item as { question?: unknown; options?: unknown; multiSelect?: unknown };
      const question = typeof record.question === "string" ? record.question.trim() : "";
      if (!question) continue;
      const options: IslandOption[] = [];
      if (Array.isArray(record.options)) {
        for (const option of record.options) {
          if (!option || typeof option !== "object") continue;
          const { label, description } = option as { label?: unknown; description?: unknown };
          if (typeof label !== "string" || !label.trim()) continue;
          options.push({
            label: label.trim(),
            description: typeof description === "string" ? description.trim() : "",
          });
        }
      }
      questions.push({ question, options, multiSelect: record.multiSelect === true });
    }
    return questions;
  } catch {
    return [];
  }
}

export function fitReplyField(field: HTMLTextAreaElement): void {
  const next = fitTextarea(field, REPLY_MAX_HEIGHT);
  field.closest(".island-compose")?.classList.toggle("is-multiline", next > 40);
}

export function sendArrowIcon(): SVGElement {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 16 16");
  svg.setAttribute("width", "14");
  svg.setAttribute("height", "14");
  svg.setAttribute("aria-hidden", "true");
  const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
  path.setAttribute("d", "M8 12.8V3.6M8 3.6 4.3 7.2M8 3.6l3.7 3.6");
  path.setAttribute("fill", "none");
  path.setAttribute("stroke", "currentColor");
  path.setAttribute("stroke-width", "1.85");
  path.setAttribute("stroke-linecap", "round");
  path.setAttribute("stroke-linejoin", "round");
  svg.append(path);
  return svg;
}

export function openExternalIcon(): SVGElement {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 16 16");
  svg.setAttribute("width", "12");
  svg.setAttribute("height", "12");
  svg.setAttribute("aria-hidden", "true");
  const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
  path.setAttribute("d", "M4.5 11.5 11.5 4.5M6.2 4.5h5.3v5.3");
  path.setAttribute("fill", "none");
  path.setAttribute("stroke", "currentColor");
  path.setAttribute("stroke-width", "1.65");
  path.setAttribute("stroke-linecap", "round");
  path.setAttribute("stroke-linejoin", "round");
  svg.append(path);
  return svg;
}

export function appendReplyField(
  parent: HTMLElement,
  placeholder: string,
  secret: boolean,
  onSend: (text: string) => void,
): HTMLInputElement | HTMLTextAreaElement {
  const compose = document.createElement("div");
  compose.className = "island-compose";
  const field = secret ? document.createElement("input") : document.createElement("textarea");
  if (field instanceof HTMLInputElement) field.type = "password";
  else field.rows = 1;
  field.className = "island-reply";
  field.placeholder = placeholder;
  field.autocomplete = "off";
  field.spellcheck = false;
  field.addEventListener("pointerdown", (event) => {
    event.stopPropagation();
    void islandClaimKeyboard().finally(() => field.focus());
  });
  field.addEventListener("compositionstart", () => {
    field.dataset.composing = "1";
  });
  field.addEventListener("compositionend", () => {
    window.setTimeout(() => {
      field.dataset.composing = "0";
      if (field instanceof HTMLTextAreaElement) fitReplyField(field);
    }, 0);
  });
  field.addEventListener("input", () => {
    if (field instanceof HTMLTextAreaElement) fitReplyField(field);
    compose.classList.toggle("is-ready", field.value.trim().length > 0);
    islandHooks.reportHeight();
  });
  const send = () => {
    const text = field.value.trim();
    if (!text) return;
    onSend(text);
  };
  field.addEventListener("keydown", (event) => {
    if (!(event instanceof KeyboardEvent)) return;
    if (
      event.key !== "Enter" ||
      event.isComposing ||
      event.shiftKey ||
      field.dataset.composing === "1"
    ) {
      return;
    }
    event.preventDefault();
    send();
  });
  const button = document.createElement("button");
  button.type = "button";
  button.className = "island-send";
  const sendLabel = t("island.send");
  button.setAttribute("aria-label", sendLabel);
  button.title = sendLabel;
  button.append(sendArrowIcon());
  button.addEventListener("click", send);
  compose.append(field, button);
  parent.append(compose);
  return field;
}

/** The question in the card goes with the row that asked it. A reply only goes to the row that is open. */
export function replyPlan(pending: IslandPending | null): { pending: IslandPending | null; target: IslandFeedRow | null } {
  const asking = islandState.lastRows.find((row) => row.needsYou) ?? null;
  if (pending) return { pending, target: asking };
  const open = islandState.openRowId ? islandState.lastRows.find((row) => row.id === islandState.openRowId) ?? null : null;
  return { pending: null, target: open };
}

export function renderActions(view: IslandView): void {
  if (!actionsEl) return;
  const expanded = view.expanded;
  const plan = replyPlan(view.pending);
  const pending = plan.pending;
  const target = plan.target;
  const requestId = !expanded
    ? ""
    : pending?.requestId || (target ? `follow:${target.id}` : "");
  const keepReply =
    requestId !== "" &&
    requestId === islandState.renderedRequest &&
    actionsEl.childElementCount > 0;
  if (keepReply) return;
  islandState.renderedRequest = requestId;
  islandState.sending = false;
  actionsEl.replaceChildren();
  if (!expanded || !requestId) return;

  if (pending?.kind === "choice") {
    const row = document.createElement("div");
    row.className = "island-ask-buttons";
    const deny = document.createElement("button");
    deny.type = "button";
    deny.className = "island-ask-deny";
    deny.textContent = t("island.deny");
    deny.addEventListener("click", () => void resolve(pending, false));
    const allow = document.createElement("button");
    allow.type = "button";
    allow.className = "island-ask-allow";
    allow.textContent = t("island.allow");
    allow.addEventListener("click", () => void resolve(pending, true));
    row.append(deny, allow);
    actionsEl.append(row);
    return;
  }

  if (pending?.kind === "options") {
    renderOptions(actionsEl, pending);
    return;
  }

  if (pending?.kind === "line" || pending?.kind === "secret") {
    appendReplyField(
      actionsEl,
      pending.kind === "secret" ? t("chat.pasteSecret") : t("island.replyPlaceholder"),
      pending.kind === "secret",
      (text) => void resolve(pending, true, text),
    );
    return;
  }

  if (!target) return;
  appendReplyField(actionsEl, t("island.replyTo", { agent: target.agent }), false, (text) => {
    void sendFollowUp(target.id, text);
  });
}

export function renderOptions(parent: HTMLElement, pending: IslandPending): void {
  const questions = questionsOf(pending);
  const picks = new Map<string, string[]>();
  const others = new Map<string, HTMLInputElement>();
  const submit = document.createElement("button");
  submit.type = "button";
  submit.className = "island-ask-submit";
  submit.textContent = t("chat.inputSubmit");
  submit.disabled = true;

  const answers = (): Record<string, string> | null => {
    const out: Record<string, string> = {};
    for (const question of questions) {
      const typed = others.get(question.question)?.value.trim() ?? "";
      const value = typed || (picks.get(question.question) ?? []).join(", ");
      if (!value) return null;
      out[question.question] = value;
    }
    return questions.length > 0 ? out : null;
  };
  const refresh = () => {
    submit.disabled = answers() === null;
  };

  questions.forEach((question, index) => {
    if (index > 0 || questions.length > 1) {
      const heading = document.createElement("p");
      heading.className = "island-ask-question";
      heading.textContent = question.question;
      parent.append(heading);
    }
    const grid = document.createElement("div");
    grid.className = "island-choices";
    question.options.forEach((option, optionIndex) => {
      const card = document.createElement("button");
      card.type = "button";
      card.className = "island-choice";
      const num = document.createElement("span");
      num.className = "island-choice-num";
      num.textContent = String(optionIndex + 1);
      const copy = document.createElement("span");
      copy.className = "island-choice-copy";
      const label = document.createElement("span");
      label.className = "island-choice-label";
      label.textContent = option.label;
      copy.append(label);
      if (option.description) {
        const note = document.createElement("span");
        note.className = "island-choice-note";
        note.textContent = option.description;
        copy.append(note);
      }
      card.append(num, copy);
      card.addEventListener("click", () => {
        const current = picks.get(question.question) ?? [];
        const next = question.multiSelect
          ? current.includes(option.label)
            ? current.filter((item) => item !== option.label)
            : [...current, option.label]
          : [option.label];
        picks.set(question.question, next);
        const typed = others.get(question.question);
        if (typed && !question.multiSelect) typed.value = "";
        grid.querySelectorAll<HTMLElement>(".island-choice").forEach((el) => {
          const text = el.querySelector(".island-choice-label")?.textContent ?? "";
          el.classList.toggle("is-selected", next.includes(text));
        });
        refresh();
      });
      grid.append(card);
    });
    parent.append(grid);
    const other = document.createElement("input");
    other.type = "text";
    other.className = "island-choice-other";
    other.placeholder = t("chat.answerOther");
    other.autocomplete = "off";
    other.spellcheck = false;
    other.addEventListener("pointerdown", (event) => {
      event.stopPropagation();
      void islandClaimKeyboard().finally(() => other.focus());
    });
    other.addEventListener("input", () => {
      if (other.value.trim()) {
        picks.set(question.question, []);
        grid.querySelectorAll(".island-choice").forEach((el) => el.classList.remove("is-selected"));
      }
      refresh();
    });
    others.set(question.question, other);
    parent.append(other);
  });

  if (questions.length === 0) {
    appendReplyField(parent, t("island.replyPlaceholder"), false, (text) => {
      void resolve(pending, true, JSON.stringify({ answers: { [pending.detail || "value"]: text } }));
    });
    return;
  }

  submit.addEventListener("click", () => {
    const picked = answers();
    if (picked) void resolve(pending, true, JSON.stringify({ answers: picked }));
  });
  const skip = document.createElement("button");
  skip.type = "button";
  skip.className = "island-ask-skip";
  skip.textContent = t("chat.answerSkip");
  skip.addEventListener("click", () => void resolve(pending, false));
  const footer = document.createElement("div");
  footer.className = "island-ask-footer";
  footer.append(submit, skip);
  parent.append(footer);
}

export async function sendFollowUp(sessionId: string, text: string): Promise<void> {
  if (islandState.sending || !actionsEl) return;
  islandState.sending = true;
  if (errorEl) errorEl.hidden = true;
  const controls = [
    ...actionsEl.querySelectorAll<HTMLButtonElement | HTMLInputElement | HTMLTextAreaElement>(
      "button, input, textarea",
    ),
  ];
  controls.forEach((el) => {
    el.disabled = true;
  });
  try {
    await islandSendText(sessionId, text);
  } catch (error) {
    showError(error);
  } finally {
    islandState.sending = false;
    controls.forEach((el) => {
      el.disabled = false;
    });
  }
}

export function appendState(meta: HTMLElement, row: IslandFeedRow): void {
  if (!row.needsYou && !row.working) return;
  const pill = document.createElement("span");
  pill.className = "island-state";
  pill.dataset.state = row.needsYou ? "waiting" : "working";
  pill.textContent = row.needsYou ? t("island.stateWaiting") : t("island.stateWorking");
  meta.prepend(pill);
}

export function askCopy(pending: IslandPending): { kicker: string; title: string } {
  if (pending.kind === "choice") return { kicker: t("island.needsConfirm"), title: "" };
  if (pending.kind === "options") {
    const questions = questionsOf(pending);
    const title = questions.length === 1 ? questions[0].question : pending.detail;
    return { kicker: t("island.askOptions"), title };
  }
  if (pending.kind === "secret") return { kicker: t("island.askSecret"), title: pending.detail };
  return { kicker: t("island.askLine"), title: pending.detail };
}

export function showPlanList(row: IslandFeedRow): boolean {
  return Boolean(row.plan?.length) && (row.working || row.needsYou || row.id === islandState.openRowId);
}

export function appendPlanProgress(copy: HTMLElement, row: IslandFeedRow): void {
  if (showPlanList(row) || !row.plan?.length) return;
  const line = document.createElement("span");
  line.className = "island-sub";
  const doing = oneLine(doingText(row.plan), 36);
  line.textContent = doing
    ? `${planProgress(row.plan)} · ${t("plan.doingNow", { item: doing })}`
    : planProgress(row.plan);
  copy.append(line);
}

export function appendPlanList(parent: HTMLElement, row: IslandFeedRow): void {
  if (!showPlanList(row) || !row.plan?.length) return;
  parent.append(renderPlanCard(row.plan, "island-plan"));
}

export function appendPermission(ask: HTMLElement, pending: IslandPending): void {
  const view = permissionView(pending);
  const what = document.createElement("div");
  what.className = "island-ask-what";
  const verb = document.createElement("span");
  verb.className = "island-ask-verb";
  verb.textContent = view.verb;
  what.append(verb);
  if (view.target) {
    const target = document.createElement("span");
    target.className = "island-ask-target";
    target.textContent = view.target;
    target.title = view.target;
    what.append(target);
  }
  ask.append(what);
  if (view.note) {
    const note = document.createElement("p");
    note.className = "island-ask-note";
    note.textContent = view.note;
    ask.append(note);
  }
  if (view.lines.length === 0) return;
  const code = document.createElement("div");
  code.className = "island-ask-code";
  for (const line of view.lines) {
    const el = document.createElement("div");
    el.className = "island-code-line";
    el.dataset.kind = line.kind;
    el.textContent = `${line.kind === "add" ? "+ " : line.kind === "del" ? "- " : ""}${line.text || " "}`;
    code.append(el);
  }
  if (view.more > 0) {
    const more = document.createElement("div");
    more.className = "island-code-more";
    more.textContent = t("island.moreLines", { n: String(view.more) });
    code.append(more);
  }
  ask.append(code);
}

export function renderAskCard(item: HTMLElement, row: IslandFeedRow, pending: IslandPending): void {
  item.classList.add("is-ask");
  const head = document.createElement("div");
  head.className = "island-ask-head";
  const avatar = paintIslandAvatar(row.runtime, row.agent);
  avatar.setAttribute("aria-label", row.agent);
  const copy = document.createElement("span");
  copy.className = "island-copy";
  const headline = document.createElement("span");
  headline.className = "island-headline";
  const title = document.createElement("span");
  title.className = "island-preview";
  title.textContent = row.preview || row.agent;
  headline.append(title);
  const sub = document.createElement("span");
  sub.className = "island-sub";
  sub.textContent = t("island.waitingFor", { agent: row.agent });
  copy.append(headline, sub);
  const open = row.id === islandState.openRowId;
  if (!open && row.plan?.length) {
    const progress = document.createElement("span");
    progress.className = "island-sub island-sub-quiet";
    const doing = oneLine(doingText(row.plan), 36);
    progress.textContent = doing
      ? `${planProgress(row.plan)} · ${t("plan.doingNow", { item: doing })}`
      : planProgress(row.plan);
    copy.append(progress);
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
  appendState(meta, row);
  head.append(avatar, copy, meta);

  const ask = document.createElement("div");
  ask.className = "island-ask";
  ask.dataset.kind = pending.kind === "choice" ? "confirm" : "question";
  const copyText = askCopy(pending);
  const top = document.createElement("div");
  top.className = "island-ask-kicker";
  const dot = document.createElement("span");
  dot.className = "island-ask-dot";
  dot.setAttribute("aria-hidden", "true");
  top.append(dot, copyText.kicker);
  ask.append(top);
  if (pending.kind === "choice") {
    appendPermission(ask, pending);
  } else if (copyText.title) {
    const heading = document.createElement("h3");
    heading.className = "island-ask-title";
    heading.textContent = copyText.title;
    ask.append(heading);
  }
  const slot = document.createElement("div");
  slot.className = "island-ask-slot";
  ask.append(slot);

  const context = document.createElement("button");
  context.type = "button";
  context.className = "island-ask-context";
  context.setAttribute("aria-expanded", String(open));
  context.textContent = open ? t("island.hideContext") : t("island.showContext");
  context.addEventListener("click", () => toggleRow(row.id));
  item.append(head, ask, context);
  if (open) {
    item.append(renderConversation(row));
    appendPlanList(item, row);
  }
}

export function placeActions(view: IslandView): void {
  if (!actionsEl || !detailEl) return;
  const plan = replyPlan(view.pending);
  const host = plan.target
    ? detailEl.querySelector<HTMLElement>(`.island-row[data-id="${CSS.escape(plan.target.id)}"]`)
    : null;
  const slot = plan.pending ? host?.querySelector<HTMLElement>(".island-ask-slot") : null;
  if (slot) {
    slot.append(actionsEl);
    actionsEl.classList.add("is-inline");
  } else if (errorEl) {
    errorEl.before(actionsEl);
    actionsEl.classList.remove("is-inline");
  }
}
