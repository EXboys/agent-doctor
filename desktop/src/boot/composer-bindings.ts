import { actionEl, attachEl, contextCompactEl, contextMeterEl, contextPopoverEl, elevatedEl, mentionMenuEl, modelBtnEl, modelMenuEl, newWorkspaceEl, openResourcesEl, promptEl, resourcesRefreshEl, resourcesSearchEl, resourcesTabsEl, screenshotEl, statusEl, workspaceActivateEl, workspaceAddEl, workspaceHintEl, workspaceSelectEl } from "../chat-dom";
import { activateSelectedWorkspace, addProjectFromAsk, askResources, assignActiveSessionWorkspace, autoResizePrompt, cancelAsk, captureScreen, closeContextPopover, closeModelMenu, compactActiveSession, isViewingRunningSession, loadAskResources, mentionMenu, openModelMenu, pickAttachments, positionContextPopover, positionModelMenu, sendAsk, setActiveSessionAutoApprove, setStatus, syncWorkspaceActivateButton, toggleContextPopover, updateContextMeter } from "../chat";
import { closeSearch } from "../chat/sidebar-search";
import { toggleMainWindow, toggleResourcesWindow } from "../chat/window-presence";
import { closeMoreMenu } from "../chat/more-menu";
import { closePhraseMenu } from "../chat/phrases";
import { chatState } from "../chat-state";
import { shouldSendOnEnter } from "../chat/send-keys";

export function bindComposerControls(): void {
  actionEl.addEventListener("click", () => {
    if (isViewingRunningSession()) void cancelAsk();
    else void sendAsk();
  });
  attachEl.addEventListener("click", () => void pickAttachments());
  screenshotEl.addEventListener("click", () => void captureScreen());
  newWorkspaceEl.addEventListener("click", () => addProjectFromAsk());
  window.addEventListener("keydown", (event) => {
    if (!(event.metaKey || event.ctrlKey) || event.altKey || event.shiftKey) return;
    if (event.key.toLowerCase() !== "o" || event.repeat) return;
    if (newWorkspaceEl.hidden || newWorkspaceEl.disabled) return;
    if (document.querySelector("#chat-shell")?.classList.contains("is-settings")) return;
    event.preventDefault();
    closeSearch();
    addProjectFromAsk();
  });
  resourcesRefreshEl.addEventListener("click", (event) => {
    event.preventDefault();
    event.stopPropagation();
    void loadAskResources();
  });
  resourcesTabsEl?.addEventListener("click", (event) => {
    const target = event.target as HTMLElement | null;
    const tab = target?.closest<HTMLButtonElement>("[data-res-tab]");
    if (!tab?.dataset.resTab) return;
    const next = tab.dataset.resTab;
    if (next === "all" || next === "skills" || next === "mcp") {
      askResources.setResourcesTab(next);
    }
  });
  resourcesSearchEl?.addEventListener("input", () => {
    askResources.setResourcesQuery(resourcesSearchEl?.value ?? "");
  });
  openResourcesEl.addEventListener("click", (event) => {
    event.preventDefault();
    event.stopPropagation();
    void toggleResourcesWindow();
  });
  workspaceAddEl.addEventListener("click", () => addProjectFromAsk());
  workspaceActivateEl.addEventListener("click", () => void activateSelectedWorkspace());
  workspaceSelectEl.addEventListener("change", () => {
    const name = workspaceSelectEl.value.trim();
    if (!name) {
      syncWorkspaceActivateButton();
      return;
    }
    assignActiveSessionWorkspace(name);
    syncWorkspaceActivateButton();
  });
  workspaceHintEl.addEventListener("dblclick", () => void toggleMainWindow());
  elevatedEl.addEventListener("change", () => {
    setActiveSessionAutoApprove(elevatedEl.checked);
  });
  document.querySelector("#chat-pick-skill")?.addEventListener("click", (event) => {
    event.preventDefault();
    event.stopPropagation();
    closeMoreMenu();
    closePhraseMenu();
    closeContextPopover();
    if (mentionMenu.isSlashMenuOpen()) {
      mentionMenu.closeSkillPicker();
      return;
    }
    mentionMenu.openSkillPicker();
  });
  promptEl.addEventListener("paste", (event) => {
    void chatState.attachments?.pasteClipboardImages(event);
  });
  promptEl.addEventListener("input", () => {
    autoResizePrompt();
    // Menu and meter rewrite the DOM. Doing that while the input method is
    // still painting marked text makes those characters jump or disappear.
    if (promptEl.dataset.composing === "1") return;
    mentionMenu.renderMentionMenu();
    updateContextMeter();
    chatState.sessions.saveComposerDraft();
    if (statusEl?.classList.contains("is-error")) setStatus("");
  });
  statusEl?.querySelector(".chat-status-dismiss")?.addEventListener("click", () => {
    setStatus("");
  });
  contextMeterEl?.addEventListener("click", (event) => {
    event.preventDefault();
    event.stopPropagation();
    closeMoreMenu();
    closePhraseMenu();
    toggleContextPopover();
  });
  contextCompactEl?.addEventListener("click", (event) => {
    event.preventDefault();
    event.stopPropagation();
    compactActiveSession();
  });
  promptEl.addEventListener("keydown", (event) => {
    if (!mentionMenuEl.hidden) {
      const options = mentionMenu.filteredMentionOptions();
      const slashOpen = mentionMenu.isSlashMenuOpen();

      if (slashOpen && (event.key === "ArrowLeft" || event.key === "ArrowRight")) {
        event.preventDefault();
        mentionMenu.cycleSlashTab(event.key === "ArrowRight" ? 1 : -1);
        return;
      }
      if (slashOpen && event.key === "Tab") {
        event.preventDefault();
        mentionMenu.cycleSlashTab(event.shiftKey ? -1 : 1);
        return;
      }
      if (event.key === "ArrowDown" && options.length > 0) {
        event.preventDefault();
        mentionMenu.mentionMenuIndex = (mentionMenu.mentionMenuIndex + 1) % options.length;
        mentionMenu.renderMentionMenu();
        return;
      }
      if (event.key === "ArrowUp" && options.length > 0) {
        event.preventDefault();
        mentionMenu.mentionMenuIndex =
          (mentionMenu.mentionMenuIndex - 1 + options.length) % options.length;
        mentionMenu.renderMentionMenu();
        return;
      }
      if (event.key === "Escape") {
        event.preventDefault();
        mentionMenu.hideMentionMenu();
        return;
      }
      if (event.key === "Enter" && !event.shiftKey && options[mentionMenu.mentionMenuIndex]) {
        event.preventDefault();
        mentionMenu.applyMentionOption(options[mentionMenu.mentionMenuIndex]);
        return;
      }
      if (!slashOpen && event.key === "Tab" && options[mentionMenu.mentionMenuIndex]) {
        event.preventDefault();
        mentionMenu.applyMentionOption(options[mentionMenu.mentionMenuIndex]);
        return;
      }
    }
    if (event.key !== "Enter") return;
    // IME candidate confirm (Chinese etc.): Enter commits the composition, not send.
    if (
      !shouldSendOnEnter({
        key: event.key,
        shiftKey: event.shiftKey,
        metaKey: event.metaKey,
        ctrlKey: event.ctrlKey,
        altKey: event.altKey,
        isComposing: event.isComposing,
        keyCode: event.keyCode,
        composing: promptEl.dataset.composing === "1",
      })
    ) {
      return;
    }
    event.preventDefault();
    void sendAsk();
  });
  promptEl.addEventListener("focus", () => {
    closeContextPopover();
  });
  promptEl.addEventListener("compositionstart", () => {
    promptEl.dataset.composing = "1";
  });
  promptEl.addEventListener("compositionend", () => {
    // Defer clear so the Enter that ends composition doesn't also send.
    window.setTimeout(() => {
      promptEl.dataset.composing = "0";
      autoResizePrompt();
      mentionMenu.renderMentionMenu();
      updateContextMeter();
    }, 0);
  });
  document.addEventListener("click", (event) => {
    if (!(event.target instanceof Node)) return;
    if (promptEl.contains(event.target)) {
      closeContextPopover();
      return;
    }
    if (mentionMenuEl.contains(event.target)) return;
    mentionMenu.hideMentionMenu();
    if (!modelBtnEl.contains(event.target) && !modelMenuEl.contains(event.target)) {
      closeModelMenu();
    }
    const wrap = contextMeterEl?.closest(".chat-context-wrap");
    const inMeter = Boolean(wrap?.contains(event.target));
    const inPopover = Boolean(contextPopoverEl?.contains(event.target));
    if (!inMeter && !inPopover) {
      closeContextPopover();
    }
  });

  modelBtnEl.addEventListener("click", (event) => {
    event.stopPropagation();
    closeContextPopover();
    if (chatState.modelMenuOpen) {
      closeModelMenu();
      return;
    }
    openModelMenu();
  });

  window.addEventListener("resize", () => {
    if (chatState.modelMenuOpen) positionModelMenu();
    if (contextPopoverEl && !contextPopoverEl.hidden) positionContextPopover();
  });
}
