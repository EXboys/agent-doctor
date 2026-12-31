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
 * icon, title, status dot + label, expand chevron, and the settings gear.
 * Clicking anywhere except the gear expands the full panel.
 */
export function renderComputerCompactRow(options: {
  phase: string;
  statusText: string;
  gear: HTMLElement;
  onExpand: () => void;
}): HTMLElement {
  const row = document.createElement("div");
  row.className = "island-computer-compact";

  const main = document.createElement("button");
  main.type = "button";
  main.className = "island-computer-compact-main";
  main.setAttribute("aria-expanded", "false");
  const expandLabel = t("island.expandReply");
  main.title = expandLabel;
  main.setAttribute("aria-label", expandLabel + " · " + options.statusText);
  main.addEventListener("click", (event) => {
    event.stopPropagation();
    options.onExpand();
  });

  const title = document.createElement("span");
  title.className = "island-computer-title";
  title.textContent = t("island.computerTitle");

  const status = document.createElement("span");
  status.className = "island-computer-status island-computer-compact-status";
  status.dataset.phase = options.phase;
  const dot = document.createElement("span");
  dot.className = "island-computer-status-dot";
  dot.setAttribute("aria-hidden", "true");
  const text = document.createElement("span");
  text.textContent = options.statusText;
  status.append(dot, text);

  const hint = document.createElement("span");
  hint.className = "island-computer-compact-chevron";
  hint.append(chevron("down"));

  main.append(createDropIcon(), title, status, hint);
  row.append(main, options.gear);
  return row;
}

/** Small chevron button that folds an idle / finished panel back to the single line. */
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
