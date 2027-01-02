import { backEl, detailEl, errorEl, hideIdleEl, islandHooks, islandState, root, screenshotEl, scrollHintEl, shotCardEl } from "./state";
import { applyStaticI18n, t } from "../i18n";
import { subscribeTaskRuns } from "../task-runs-client";
import { bindIslandComputerBar, refreshIslandComputerBar } from "./computer-bar";
import { bindLocaleSync } from "../locale-sync";
import { pointerOverIsland, setHover, showError, showSendResult } from "./ask-view";
import { watchChipViewMismatch } from "./chip-sync";
import { bindStatusChipDrag } from "./drag";
import { acceptIslandShot, acceptIslandShotSent, acceptIslandShots, dismissShot, noteShotSendResult, startAnotherShot } from "./shot-view";
import { leaveFocus } from "./feed-view";
import { currentIslandShot, currentIslandView, islandHideWhenIdle, islandSetHideWhenIdle, islandSetHover, startRegionCapture } from "../ipc";
import type { IslandView } from "./track";

export function boot(): void {
  applyStaticI18n();
  bindIslandComputerBar({
    onResize: () => {
      islandState.reportedHeight = 0;
      islandHooks.reportHeight();
    },
  });
  bindLocaleSync(() => {
    applyStaticI18n();
    refreshIslandComputerBar();
    if (islandState.lastView) islandHooks.render(islandState.lastView);
  });
  scrollHintEl?.addEventListener("click", () => {
    if (!detailEl) return;
    detailEl.scrollTo({ top: detailEl.scrollHeight, behavior: "smooth" });
  });
  detailEl?.addEventListener("scroll", islandHooks.syncScrollHint, { passive: true });
  if (detailEl) new ResizeObserver(islandHooks.syncScrollHint).observe(detailEl);
  if (shotCardEl) {
    new ResizeObserver(() => {
      if (!root?.classList.contains("is-shot")) return;
      islandHooks.reportHeight();
    }).observe(shotCardEl);
  }
  detailEl?.addEventListener(
    "wheel",
    (event) => {
      if (!detailEl || !event.deltaY) return;
      let node = event.target instanceof Element ? event.target : null;
      let blocked = false;
      while (node && node !== detailEl) {
        if (node instanceof HTMLElement && node.scrollHeight > node.clientHeight + 1) {
          const overflowY = getComputedStyle(node).overflowY;
          if (overflowY === "auto" || overflowY === "scroll") {
            const atTop = node.scrollTop <= 0;
            const atBottom = node.scrollTop + node.clientHeight >= node.scrollHeight - 1;
            if ((event.deltaY < 0 && !atTop) || (event.deltaY > 0 && !atBottom)) return;
            blocked = true;
          }
        }
        node = node.parentElement;
      }
      if (!blocked) return;
      const before = detailEl.scrollTop;
      detailEl.scrollTop += event.deltaY;
      if (detailEl.scrollTop !== before) event.preventDefault();
    },
    { passive: false },
  );
  root?.addEventListener("mouseenter", () => {
    if (document.documentElement.classList.contains("is-status-chip")) return;
    setHover(true);
  });
  root?.addEventListener("mousemove", () => {
    if (document.documentElement.classList.contains("is-status-chip")) return;
    setHover(true);
  });
  root?.addEventListener("mousedown", (event) => {
    const target = event.target instanceof Element ? event.target : null;
    const onControl = Boolean(
      target?.closest(
        "input, textarea, button, a, .island-row-body, .island-shot-card, .island-computer-bar",
      ),
    );
    // Cancelling mousedown also cancels the click, so buttons such as
    // 「查看更多」 would never run.
    if (!onControl) event.preventDefault();
    // Windows expands from the chip drag gesture (click with almost no
    // movement). Hover-to-peek stays off so dragging the chip does not
    // accidentally grow into a card.
    if (document.documentElement.classList.contains("is-status-chip")) return;
    setHover(true, true);
  });
  bindStatusChipDrag(root);
  root?.addEventListener("mouseleave", () => setHover(false));
  window.addEventListener("blur", () => {
    // On Windows WebView2, `:hover` can stay stale after clicking outside the
    // island window. Losing focus always means the person clicked elsewhere.
    if (document.documentElement.classList.contains("is-status-chip")) {
      setHover(false, false, true);
      return;
    }
    if (!pointerOverIsland()) setHover(false);
  });
  document.addEventListener("keydown", (event) => {
    if (event.key !== "Escape" || event.isComposing) return;
    if (islandState.shot?.phase === "compose") {
      event.preventDefault();
      dismissShot();
      return;
    }
    if (islandState.openRowId) {
      event.preventDefault();
      leaveFocus();
      return;
    }
    if (root?.classList.contains("is-expanded")) {
      event.preventDefault();
      window.clearTimeout(islandState.hoverTimer);
      if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
      islandState.pointerInside = false;
      void islandSetHover(false, false).catch(() => {});
    }
  });
  hideIdleEl?.addEventListener("change", () => {
    if (!hideIdleEl) return;
    void islandSetHideWhenIdle(hideIdleEl.checked).catch(() => {});
  });
  backEl?.addEventListener("click", (event) => {
    event.stopPropagation();
    leaveFocus();
  });
  screenshotEl?.addEventListener("mousedown", (event) => {
    event.stopPropagation();
  });
  screenshotEl?.addEventListener("click", (event) => {
    event.stopPropagation();
    if (islandState.shot?.phase === "compose") {
      startAnotherShot();
      return;
    }
    islandState.pointerInside = false;
    void startRegionCapture().catch((error) => {
      showError(error);
    });
  });
  void islandHideWhenIdle()
    .then((hide) => {
      if (hideIdleEl) hideIdleEl.checked = hide;
    })
    .catch(() => {});
  void subscribeTaskRuns((snapshot) => {
    islandState.taskRuns = snapshot.runs;
    islandState.taskEvents = snapshot.events ?? [];
    islandState.taskRunsVersion = snapshot.version;
    islandState.feedSig = "";
    if (islandState.lastView) islandHooks.render(islandState.lastView);
  });
  let viewSeq = 0;
  const syncIslandView = () => {
    const seq = ++viewSeq;
    void currentIslandView()
      .then((view) => {
        if (seq === viewSeq) islandHooks.render(view);
      })
      .catch(() => {});
  };
  syncIslandView();
  // The native window is resized to the card before `island-view` is emitted.
  // If that event is missed, the collapsed pill stays at the bottom of the
  // tall black window, and leaving does not fold it because the page still
  // thinks the chip is collapsed. Read the view again after the resize.
  window.addEventListener("resize", () => {
    syncIslandView();
  });
  watchChipViewMismatch(root, syncIslandView);
  void currentIslandShot()
    .then((paths) => {
      const list = (Array.isArray(paths) ? paths : [paths]).map((item) => String(item).trim()).filter(Boolean);
      if (list.length) acceptIslandShots(list);
    })
    .catch(() => {});
  void import("@tauri-apps/api/event")
    .then(({ listen }) => {
      void listen<{ sessionId?: string; status?: string }>("island-send-result", (event) => {
        const status = event.payload?.status ?? "failed";
        const sessionId = event.payload?.sessionId ?? "";
        if (islandState.shot?.phase === "sent") noteShotSendResult(status, sessionId);
        else showSendResult(status);
      }).catch(() => {});
    })
    .catch(() => {});
  void import("@tauri-apps/api/webviewWindow")
    .then(({ getCurrentWebviewWindow }) => {
      const islandWindow = getCurrentWebviewWindow();
      void islandWindow.listen<IslandView>("island-view", (event) => {
        viewSeq += 1;
        islandHooks.render(event.payload);
      })
        // A change between the first read and this subscription was missed.
        .then(() => {
          if (document.documentElement.classList.contains("is-status-chip")) syncIslandView();
        })
        .catch(() => {});
      void islandWindow.listen<{ path?: string }>("island-shot", (event) => {
        acceptIslandShot(event.payload?.path ?? "");
      });
      void islandWindow.listen<{ path?: string; text?: string; sessionId?: string }>(
        "island-shot-sent",
        (event) => {
          acceptIslandShotSent(event.payload ?? {});
        },
      );
      void islandWindow.listen<string>("island-shot-failed", (event) => {
        const raw = String(event.payload ?? "").trim();
        const plain =
          raw && !raw.includes("/") && !raw.includes("\\") && raw.length < 200
            ? raw
            : t("chat.screenshotFailed");
        islandState.shotError = plain;
        setHover(true, true);
        if (islandState.lastView) islandHooks.render(islandState.lastView);
        else if (errorEl) {
          errorEl.hidden = false;
          errorEl.textContent = plain;
        }
      });
    })
    .catch(() => {});
}
