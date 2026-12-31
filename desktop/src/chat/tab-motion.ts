/** Shared sliding selection and directional content transitions for segmented tabs. */

const EASING = "cubic-bezier(0.22, 1, 0.36, 1)";
const reducedMotion = () => window.matchMedia("(prefers-reduced-motion: reduce)");

type Geometry = { x: number; y: number; width: number; height: number };

function isVisible(el: HTMLElement): boolean {
  return el.getClientRects().length > 0;
}

function measure(container: HTMLElement, tab: HTMLElement): Geometry {
  // Use fractional bounds, correcting for any scale applied by a window animation.
  const outer = container.getBoundingClientRect();
  const inner = tab.getBoundingClientRect();
  const style = getComputedStyle(container);
  const width = parseFloat(style.width);
  const height = parseFloat(style.height);
  const sx = width > 0 ? outer.width / width : 1;
  const sy = height > 0 ? outer.height / height : 1;
  if (!sx || !sy || style.boxSizing !== "border-box") {
    return { x: tab.offsetLeft, y: tab.offsetTop, width: tab.offsetWidth, height: tab.offsetHeight };
  }
  return {
    x: (inner.left - outer.left) / sx - (parseFloat(style.borderLeftWidth) || 0) + container.scrollLeft,
    y: (inner.top - outer.top) / sy - (parseFloat(style.borderTopWidth) || 0) + container.scrollTop,
    width: inner.width / sx,
    height: inner.height / sy,
  };
}

interface SegmentedTabsOptions {
  container: HTMLElement;
  content: (tab: HTMLElement) => (HTMLElement | null)[];
  /** The element whose visibility determines whether this group can animate. */
  scope?: HTMLElement;
}

function bindSegmentedTabs({ container, content, scope }: SegmentedTabsOptions) {
  const tabs = Array.from(container.querySelectorAll<HTMLElement>(':scope > [role="tab"]'));
  const indicator = document.createElement("span");
  indicator.className = "segmented-tab-indicator";
  indicator.setAttribute("aria-hidden", "true");
  container.append(indicator);

  const selected = () => tabs.findIndex((tab) => tab.getAttribute("aria-selected") === "true" && !tab.hidden);
  let current = selected();
  let geometry: Geometry | null = null;
  let animations: Animation[] = [];

  const cancelContent = () => {
    for (const animation of animations) animation.cancel();
    animations = [];
  };

  const place = (animate: boolean) => {
    const tab = tabs[current];
    if (!tab || !isVisible(container) || (scope && !isVisible(scope))) {
      geometry = null;
      return;
    }
    const next = measure(container, tab);
    if (next.width <= 0 || next.height <= 0) {
      geometry = null;
      return;
    }
    const same =
      geometry !== null &&
      Math.abs(geometry.x - next.x) < 0.1 &&
      Math.abs(geometry.y - next.y) < 0.1 &&
      Math.abs(geometry.width - next.width) < 0.1 &&
      Math.abs(geometry.height - next.height) < 0.1;
    if (same && container.hasAttribute("data-tab-motion")) return;

    const slide = animate && geometry !== null && !reducedMotion().matches;
    if (!slide) indicator.style.transition = "none";
    indicator.style.transform = "translateX(" + next.x + "px) translateY(" + next.y + "px)";
    indicator.style.width = next.width + "px";
    indicator.style.height = next.height + "px";
    if (!slide) {
      // Commit the resting position before restoring transitions or revealing the indicator.
      void indicator.offsetWidth;
      indicator.style.removeProperty("transition");
    }
    geometry = next;
    container.setAttribute("data-tab-motion", "");
  };

  const sync = (allowContent = true): boolean => {
    const next = selected();
    if (next < 0) return false;
    if (next === current) {
      place(false);
      return false;
    }
    const previous = current;
    current = next;
    place(true);
    cancelContent();

    const visible = isVisible(container) && (!scope || isVisible(scope));
    if (!visible || !allowContent || previous < 0 || reducedMotion().matches) return true;

    const offset = next > previous ? 14 : -14;
    for (const panel of content(tabs[next])) {
      if (!panel || panel.hidden || !isVisible(panel) || typeof panel.animate !== "function") continue;
      const animation = panel.animate(
        [
          { transform: "translateX(" + offset + "px)", opacity: 0 },
          { transform: "translateX(0)", opacity: 1 },
        ],
        { duration: 210, easing: EASING, fill: "backwards" },
      );
      animations.push(animation);
      animation.onfinish = () => {
        animations = animations.filter((item) => item !== animation);
      };
    }
    return true;
  };

  place(false);
  const resize = new ResizeObserver(() => place(false));
  resize.observe(container);
  for (const tab of tabs) resize.observe(tab);

  const fontsChanged = () => place(false);
  document.fonts?.addEventListener("loadingdone", fontsChanged);
  window.addEventListener("resize", fontsChanged);

  const motion = reducedMotion();
  const onMotionChange = () => {
    if (motion.matches) {
      cancelContent();
      geometry = null;
      place(false);
    }
  };
  motion.addEventListener("change", onMotionChange);

  return {
    sync,
    cancelContent,
    refresh: () => {
      geometry = null;
      place(false);
    },
    dispose: () => {
      cancelContent();
      resize.disconnect();
      document.fonts?.removeEventListener("loadingdone", fontsChanged);
      window.removeEventListener("resize", fontsChanged);
      motion.removeEventListener("change", onMotionChange);
      indicator.remove();
      container.removeAttribute("data-tab-motion");
    },
  };
}

let cleanup: (() => void) | null = null;

/** Observe the rendered tab state so clicks, keyboard actions and deep links share one transition. */
export function bindChatTabMotion(): void {
  if (cleanup) return;
  const modes = document.querySelector<HTMLElement>("#chat-workspace-modes");
  const assistantTabs = document.querySelector<HTMLElement>("#chat-assistant-tabs");
  const main = document.querySelector<HTMLElement>("#chat-main");
  const assistant = document.querySelector<HTMLElement>("#chat-schedule");
  if (!modes || !assistantTabs || !main || !assistant) return;

  const workspace = bindSegmentedTabs({
    container: modes,
    content: (tab) =>
      tab.id === "chat-schedule-open"
        ? [assistant]
        : Array.from(main.querySelectorAll<HTMLElement>(":scope > .chat-top, :scope > #chat-log, :scope > .chat-composer")),
  });

  const assistantGroup = bindSegmentedTabs({
    container: assistantTabs,
    scope: assistant,
    content: (tab) => [
      document.getElementById("chat-assistant-" + tab.dataset.assistantTab + "-pane"),
    ],
  });

  let assistantOpen = !assistant.hidden;
  const observer = new MutationObserver(() => {
    const open = !assistant.hidden;
    const workspaceChanged = workspace.sync();
    if (open !== assistantOpen || workspaceChanged) {
      assistantGroup.cancelContent();
      assistantGroup.refresh();
      assistantGroup.sync(false);
    } else if (!open) {
      assistantGroup.sync(false);
      assistantGroup.refresh();
    } else {
      assistantGroup.sync();
    }
    assistantOpen = open;
  });

  const attributes: MutationObserverInit = {
    attributes: true,
    attributeFilter: ["aria-selected", "hidden", "class"],
  };
  observer.observe(modes, { ...attributes, subtree: true });
  observer.observe(assistantTabs, { ...attributes, subtree: true });
  observer.observe(assistant, { attributes: true, attributeFilter: ["hidden"] });

  cleanup = () => {
    observer.disconnect();
    workspace.dispose();
    assistantGroup.dispose();
    cleanup = null;
  };
}

if (import.meta.hot) {
  import.meta.hot.dispose(() => cleanup?.());
}
