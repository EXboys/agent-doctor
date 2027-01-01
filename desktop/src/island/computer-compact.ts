import { t } from "../i18n";
import { createDropIcon } from "./computer-icons";

function chevron(direction: "down" | "up"): SVGElement {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", "0 0 16 16");
  svg.setAttribute("width", "12");
  svg.setAttribute("height", "12");
  svg.setAttribute("aria-hidden", "true");
  const path = document.createElementNS(ns, "path");
  path.setAttribute("d", direction === "down" ? "M4 6.5 8 10.5 12 6.5" : "M4 9.5 8 5.5 12 9.5");
  path.setAttribute("fill", "none");
  path.setAttribute("stroke", "currentColor");
  path.setAttribute("stroke-width", "1.7");
  path.setAttribute("stroke-linecap", "round");
  path.setAttribute("stroke-linejoin", "round");
  svg.append(path);
  return svg;
}

/**
 * Single-line computer-control strip for idle / finished states:
 * icon, title, status dot + label, and direct controls. Only the left status
 * area (including the chevron) expands the full panel or recent steps.
 */
export function renderComputerCompactRow(options: {
  phase: string;
  statusText: string;
  mode: HTMLElement | null;
  mic: HTMLElement;
  duplex: HTMLElement | null;
  gear: HTMLElement | null;
  onExpand: () => void;
  expandable: boolean;
  computer?: boolean;
}): HTMLElement {
  const row = document.createElement("div");
  row.className = "island-computer-compact";

  const computer = options.computer !== false;
  const expandable = computer && options.expandable;
  const titleText = computer ? t("island.computerTitle") : t("island.liveDuplexStart");
  let main: HTMLElement;
  if (expandable) {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "island-computer-compact-main";
    button.setAttribute("aria-expanded", "false");
    const expandLabel = t("island.expandReply");
    button.title = titleText + " · " + options.statusText + " — " + expandLabel;
    button.setAttribute("aria-label", expandLabel + " · " + options.statusText);
    button.addEventListener("click", (event) => {
      event.stopPropagation();
      options.onExpand();
    });
    main = button;
  } else {
    main = document.createElement("div");
    main.className = "island-computer-compact-main is-static";
  }

  const title = document.createElement("span");
  title.className = "island-computer-title";
  title.textContent = titleText;

  const status = document.createElement("span");
  status.className = "island-computer-status island-computer-compact-status";
  status.dataset.phase = options.phase;
  const dot = document.createElement("span");
  dot.className = "island-computer-status-dot";
  dot.setAttribute("aria-hidden", "true");
  const text = document.createElement("span");
  text.textContent = options.statusText;
  status.append(dot, text);

  main.append(createDropIcon(), title);
  if (computer) main.append(status);
  if (expandable) {
    const hint = document.createElement("span");
    hint.className = "island-computer-compact-chevron";
    hint.append(chevron("down"));
    main.append(hint);
  }

  const actions = document.createElement("div");
  actions.className = "island-computer-compact-actions";
  for (const control of [options.mode, options.mic, options.duplex, options.gear]) {
    if (control) actions.append(control);
  }
  // Shared controls keep their own handlers; isolate their clicks from the outer row.
  actions.addEventListener("click", (event) => event.stopPropagation());
  row.append(main, actions);
  return row;
}

export function appendComputerIdleNotices(
  bar: HTMLElement,
  modeNotice: string,
  voice: { phase: string; error: string },
): void {
  const voiceError = voice.phase === "error" ? voice.error.trim() || t("island.voiceCancelled") : "";
  for (const message of [modeNotice, voiceError]) {
    if (!message) continue;
    const notice = document.createElement("p");
    notice.className = "island-computer-notice";
    notice.textContent = message;
    bar.append(notice);
    bar.classList.remove("is-folded");
  }
}

/** Small chevron button that folds a finished panel back to the single line. */
export function createComputerCollapseButton(onCollapse: () => void): HTMLButtonElement {
  const btn = document.createElement("button");
  btn.type = "button";
  btn.className = "island-computer-collapse";
  const label = t("island.collapseReply");
  btn.title = label;
  btn.setAttribute("aria-label", label);
  btn.setAttribute("aria-expanded", "true");
  btn.append(chevron("up"));
  btn.addEventListener("click", (event) => {
    event.stopPropagation();
    onCollapse();
  });
  return btn;
}
