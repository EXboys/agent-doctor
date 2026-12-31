import { invoke } from "@tauri-apps/api/core";
import { emit, listen } from "@tauri-apps/api/event";
import { captureToolboxSnapshot } from "./toolbox-snapshot";
import { capsuleTransform, type CapsuleFraction } from "./toolbox-geometry";

type UnfoldPayload = {
  dockSide?: "left" | "right" | "none";
  capsule?: CapsuleFraction | null;
};

const root = document.documentElement;

/** Drop a mouse/window focus ring or stray text selection left by opening the toolbox. */
export function clearStrayFocus(): void {
  const active = document.activeElement;
  if (active instanceof HTMLElement && active !== document.body) {
    const editing = active.matches("input, textarea, select, [contenteditable='true']");
    if (!editing && !active.matches(":focus-visible")) active.blur();
    else if (!editing && root.classList.contains("dock-opened-by-pointer")) active.blur();
  }
  const selection = window.getSelection();
  if (selection && !selection.isCollapsed && selection.anchorNode?.parentElement?.closest("input, textarea, [contenteditable='true']") == null) {
    selection.removeAllRanges();
  }
}

function clearSoon(): void {
  clearStrayFocus();
  requestAnimationFrame(clearStrayFocus);
  window.setTimeout(clearStrayFocus, 60);
}

function restartAnimation(className: string): void {
  root.classList.remove("dock-unfolding", "dock-folding");
  void root.offsetWidth;
  root.classList.add(className);
}

export function bindToolboxUnfold(): void {
  bindDockUnfold("dock-toolbox-unfold", "dock-toolbox-fold");
}

/** Ask window opened or closed from a capsule agent icon: same unfold/fold. */
export function bindAskUnfold(): void {
  const ready = bindDockUnfold("dock-ask-unfold", "dock-ask-fold");
  // macOS animates the native window; only CSS animations need a cold-open replay.
  if (!/Mac/i.test(navigator.userAgent)) {
    void ready.then(() => emit("dock-ask-ready")).catch(() => {});
  }
}

/** Place the CSS animation on the capsule's current position (Windows/Linux). */
function applyCapsuleGeometry(payload: UnfoldPayload | null | undefined): void {
  const body = document.body;
  const transform = capsuleTransform(payload?.capsule, body.offsetWidth, body.offsetHeight);
  root.classList.toggle("dock-from-capsule", transform !== null);
  if (transform !== null) {
    root.style.setProperty("--dock-capsule-transform", transform);
  } else {
    root.style.removeProperty("--dock-capsule-transform");
  }
}

function bindDockUnfold(unfoldEvent: string, foldEvent: string): Promise<unknown> {
  const toolbox = unfoldEvent === "dock-toolbox-unfold";
  let foldTimer = 0;
  let unfoldRaf = 0;
  const unfoldReady = listen<UnfoldPayload>(unfoldEvent, (event) => {
    const side = event.payload?.dockSide ?? "none";
    root.classList.toggle("dock-from-left", side === "left");
    root.classList.toggle("dock-from-right", side === "right");
    root.classList.add("dock-opened-by-pointer");
    if (unfoldRaf) cancelAnimationFrame(unfoldRaf);
    if (toolbox) applyCapsuleGeometry(event.payload);
    root.classList.add("dock-unfold-prep");
    root.classList.remove("dock-unfolding", "dock-folding");
    unfoldRaf = requestAnimationFrame(() => {
      unfoldRaf = 0;
      if (toolbox) applyCapsuleGeometry(event.payload);
      root.classList.remove("dock-unfold-prep");
      restartAnimation("dock-unfolding");
      clearSoon();
    });
  }).catch(() => {});

  void listen<UnfoldPayload | null>(foldEvent, (event) => {
    if (toolbox) {
      if (unfoldRaf) cancelAnimationFrame(unfoldRaf);
      unfoldRaf = 0;
      applyCapsuleGeometry(event.payload);
    }
    root.classList.remove("dock-unfold-prep");
    restartAnimation("dock-folding");
    // Drop the folded state after the window hides so the next open
    // from the tray or menu is not left transparent.
    if (toolbox && foldTimer) window.clearTimeout(foldTimer);
    foldTimer = window.setTimeout(() => root.classList.remove("dock-folding"), 240);
  }).catch(() => {});

  window.addEventListener("keydown", (event) => {
    if (event.key === "Tab") root.classList.remove("dock-opened-by-pointer");
  }, true);

  const done = (event: AnimationEvent) => {
    if (event.target !== document.body) return;
    if (event.animationName === "dock-toolbox-unfold" || event.animationName === "dock-toolbox-grow") {
      root.classList.remove("dock-unfolding");
    }
  };
  document.body.addEventListener("animationend", done);
  return unfoldReady;
}

type SnapshotRequest = { id: number; mode: "unfold" | "fold" };

/** Windows/Linux: hand a picture of this page to the transparent overlay. */
export function bindToolboxSnapshot(): void {
  if (/Mac/i.test(navigator.userAgent)) return;
  void listen<SnapshotRequest>("dock-toolbox-snapshot", async (event) => {
    const { id } = event.payload;
    const reduced = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    const image = reduced ? null : await captureToolboxSnapshot();
    await invoke("dock_toolbox_snapshot_result", { id, image, reducedMotion: reduced }).catch(() => {});
  }).catch(() => {});
}
