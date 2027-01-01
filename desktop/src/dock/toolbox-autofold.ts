import { dockSetMainAutofoldHold, dockToggleMain } from "../ipc/dock";

const PIN_STORAGE_KEY = "ad.toolbox.pinned";

const HOLD_SELECTOR = [
  "dialog[open]",
  '[role="dialog"]',
  '[role="alertdialog"]',
  '[aria-modal="true"]',
  ".modal",
  ".modal-backdrop",
  ".drawer",
  "#personal-form-view",
  "#video-form-view",
  "#subscription-login",
  "#subscription-detail",
  "details#remote-bootstrap-host[open]",
  "details#remote-add-project[open]",
  ".install-reply-form",
].join(",");

const EDITABLE_INPUTS = new Set([
  "text", "password", "url", "search", "email", "number", "tel",
  "date", "datetime-local", "month", "week", "time",
]);
const BLUR_MEMORY_MS = 500;

export function bindToolboxAutofold(
  win: Window = window,
  send: (held: boolean) => Promise<unknown> = dockSetMainAutofoldHold,
  now: () => number = () => Date.now(),
  fold: () => Promise<unknown> = dockToggleMain,
): () => void {
  const doc = win.document;
  let editing: HTMLElement | null = null;
  let recent: HTMLElement | null = null;
  let recentAt = -Infinity;
  let inactive = false;
  let nativeDialogs = 0;
  let pinned = false;
  try {
    pinned = win.localStorage?.getItem(PIN_STORAGE_KEY) === "1";
  } catch {
    pinned = false;
  }
  let last: boolean | undefined;
  let mutationTimer: number | undefined;
  let focusTimer: number | undefined;
  let disposed = false;

  function element(target: EventTarget | null): HTMLElement | null {
    const candidate = target as (Node & Partial<HTMLElement>) | null;
    if (!candidate) return null;
    if (candidate.nodeType === 1) return candidate as HTMLElement;
    return candidate.parentElement ?? null;
  }

  function visible(el: HTMLElement): boolean {
    if (!el.isConnected) return false;
    for (let node: HTMLElement | null = el; node; node = node.parentElement) {
      if (node.hidden || node.hasAttribute("inert")) return false;
      const style = win.getComputedStyle(node);
      if (style.display === "none" || style.visibility === "hidden") return false;
      if (node.classList.contains("modal") || node.classList.contains("modal-backdrop") || node.classList.contains("drawer")) {
        if (node.getAttribute("aria-hidden") === "true") return false;
      }
    }
    return true;
  }

  function editable(target: EventTarget | null, labels = false): HTMLElement | null {
    let el = element(target);
    if (!el) return null;
    if (labels) {
      const label = el.closest("label") as HTMLLabelElement | null;
      const id = label?.getAttribute("for");
      const control = id ? doc.getElementById(id) : label?.control;
      if (control) el = control as HTMLElement;
    }
    const found = el.closest("input, textarea, select, [contenteditable]") as HTMLElement | null;
    if (!found) return null;
    if (found.hasAttribute("disabled")) return null;
    switch (found.tagName) {
      case "INPUT":
        return EDITABLE_INPUTS.has((found.getAttribute("type") ?? "text").toLowerCase()) ? found : null;
      case "TEXTAREA":
      case "SELECT":
        return found;
      default: {
        const value = found.getAttribute("contenteditable");
        return value === "" || value === "true" || value === "plaintext-only" ? found : null;
      }
    }
  }

  // IPC responses are serialized so an older value cannot overwrite a newer one.
  let sending = false;
  let desired = false;
  function publish(held: boolean): void {
    desired = held;
    if (sending || last === desired || disposed) return;
    sending = true;
    const value = desired;
    last = value;
    let request: Promise<unknown>;
    try {
      request = send(value);
    } catch (error) {
      request = Promise.reject(error);
    }
    void request
      .catch(() => {
        last = undefined;
      })
      .finally(() => {
        sending = false;
        if (!disposed && last !== undefined && last !== desired) publish(desired);
      });
  }

  function clearEditing(): void {
    editing = null;
    recent = null;
    recentAt = -Infinity;
  }

  function isFormOpen(): boolean {
    return Array.from(doc.querySelectorAll<HTMLElement>(HOLD_SELECTOR)).some(visible);
  }

  function isZh(): boolean {
    return !doc.documentElement.lang.toLowerCase().startsWith("en");
  }

  function syncToolbarControls(): void {
    const zh = isZh();
    const pinBtn = doc.getElementById("toolbox-pin");
    if (pinBtn) {
      pinBtn.classList.toggle("is-pinned", pinned);
      pinBtn.setAttribute("aria-pressed", pinned ? "true" : "false");
      const label = pinned
        ? zh
          ? "已钉住（点一下恢复失焦自动收起）"
          : "Pinned (click to auto-fold on blur)"
        : zh
          ? "钉住窗口（失焦不自动收起）"
          : "Pin open (stay open on blur)";
      pinBtn.setAttribute("title", label);
      pinBtn.setAttribute("aria-label", label);
    }
    const foldBtn = doc.getElementById("toolbox-fold");
    if (foldBtn) {
      const label = zh ? "收起为胶囊 (Esc)" : "Fold into capsule (Esc)";
      foldBtn.setAttribute("title", label);
      foldBtn.setAttribute("aria-label", label);
    }
  }

  function sync(): void {
    if (disposed) return;
    if (editing && !visible(editing)) {
      editing = null;
    }
    syncToolbarControls();
    publish(pinned || isFormOpen() || nativeDialogs > 0 || editing !== null);
  }

  function onPinClick(): void {
    pinned = !pinned;
    try {
      win.localStorage?.setItem(PIN_STORAGE_KEY, pinned ? "1" : "0");
    } catch {
      /* ignore */
    }
    sync();
  }

  function onFoldClick(): void {
    void Promise.resolve(fold()).catch(() => {});
  }

  function onKeyDown(event: KeyboardEvent): void {
    if (event.key !== "Escape" || event.defaultPrevented || event.isComposing) return;
    if (event.metaKey || event.ctrlKey || event.altKey) return;
    if (editing !== null || editable(event.target) !== null || isFormOpen() || nativeDialogs > 0) return;
    event.preventDefault();
    void Promise.resolve(fold()).catch(() => {});
  }

  function onFocusIn(event: FocusEvent): void {
    inactive = false;
    const field = editable(event.target);
    if (field) {
      editing = field;
      recent = null;
    } else {
      clearEditing();
    }
    sync();
  }

  function onFocusOut(event: FocusEvent): void {
    const field = editable(event.target);
    if (!field) {
      scheduleMutation();
      return;
    }
    recent = field;
    recentAt = now();
    const next = editable(event.relatedTarget);
    if (next) {
      editing = next;
      sync();
      return;
    }
    win.clearTimeout(focusTimer);
    // The window blur event can arrive just after the input's blur event.
    // Keep the hold during that handoff, then release it if focus stayed inside.
    focusTimer = win.setTimeout(resolveFocusOut, 0);
    sync();
  }

  function resolveFocusOut(): void {
    focusTimer = undefined;
    if (inactive) return;
    const active = editable(doc.activeElement);
    if (active) {
      editing = active;
    } else if (!doc.hasFocus()) {
      inactive = true;
    } else {
      editing = null;
    }
    sync();
  }

  function onPointerDown(event: Event): void {
    inactive = false;
    win.clearTimeout(focusTimer);
    const field = editable(event.target, true);
    if (field) {
      editing = field;
      recent = null;
    } else {
      clearEditing();
    }
    sync();
  }

  function onWindowBlur(event: FocusEvent): void {
    if (event.target !== win) return;
    inactive = true;
    win.clearTimeout(focusTimer);
    editing =
      editable(doc.activeElement) ??
      editing ??
      (recent && now() - recentAt <= BLUR_MEMORY_MS ? recent : null);
    sync();
  }

  function onWindowFocus(event: FocusEvent): void {
    if (event.target !== win) return;
    inactive = false;
    win.clearTimeout(focusTimer);
    editing = editable(doc.activeElement) ?? editing;
    sync();
  }

  function onChange(event: Event): void {
    const field = event.type === "input" ? editable(event.target) : null;
    if (field) editing = field;
    scheduleMutation();
  }

  function scheduleMutation(): void {
    if (mutationTimer !== undefined || disposed) return;
    mutationTimer = win.setTimeout(() => {
      mutationTimer = undefined;
      sync();
    }, 30);
  }

  // Native file pickers and confirmation dialogs take focus on every platform.
  type Invoke = (command: string, ...args: unknown[]) => Promise<unknown>;
  const internals = (win as Window & { __TAURI_INTERNALS__?: { invoke?: Invoke } }).__TAURI_INTERNALS__;
  const originalInvoke = internals?.invoke;
  let wrapper: Invoke | undefined;
  if (internals && originalInvoke) {
    const original = originalInvoke;
    wrapper = function (command: string, ...args: unknown[]) {
      if (!["plugin:dialog|open", "plugin:dialog|save", "plugin:dialog|message"].includes(command)) {
        return original.call(internals, command, ...args);
      }
      nativeDialogs++;
      sync();
      const release = () => {
        nativeDialogs = Math.max(0, nativeDialogs - 1);
        sync();
      };
      try {
        return Promise.resolve(original.call(internals, command, ...args)).finally(release);
      } catch (error) {
        release();
        throw error;
      }
    };
    try {
      const descriptor = Object.getOwnPropertyDescriptor(internals, "invoke");
      if (descriptor && !descriptor.writable && !descriptor.configurable) {
        wrapper = undefined;
      } else {
        internals.invoke = wrapper;
        if (internals.invoke !== wrapper) wrapper = undefined;
      }
    } catch {
      wrapper = undefined;
    }
  }

  const Observer = (win as Window & typeof globalThis).MutationObserver ?? globalThis.MutationObserver;
  const observer = new Observer(scheduleMutation);
  observer.observe(doc.documentElement, {
    subtree: true,
    childList: true,
    attributes: true,
    attributeFilter: ["hidden", "open", "class", "style", "role", "aria-modal", "aria-hidden", "inert", "contenteditable"],
  });

  const pinBtn = doc.getElementById("toolbox-pin");
  const foldBtn = doc.getElementById("toolbox-fold");
  pinBtn?.addEventListener("click", onPinClick);
  foldBtn?.addEventListener("click", onFoldClick);
  doc.addEventListener("keydown", onKeyDown);
  doc.addEventListener("focusin", onFocusIn, true);
  doc.addEventListener("focusout", onFocusOut, true);
  doc.addEventListener("pointerdown", onPointerDown, true);
  doc.addEventListener("input", onChange, true);
  doc.addEventListener("toggle", onChange, true);
  doc.addEventListener("close", onChange, true);
  win.addEventListener("blur", onWindowBlur);
  win.addEventListener("focus", onWindowFocus);

  editing = editable(doc.activeElement);
  sync();

  return () => {
    observer.disconnect();
    win.clearTimeout(mutationTimer);
    win.clearTimeout(focusTimer);
    pinBtn?.removeEventListener("click", onPinClick);
    foldBtn?.removeEventListener("click", onFoldClick);
    doc.removeEventListener("keydown", onKeyDown);
    doc.removeEventListener("focusin", onFocusIn, true);
    doc.removeEventListener("focusout", onFocusOut, true);
    doc.removeEventListener("pointerdown", onPointerDown, true);
    doc.removeEventListener("input", onChange, true);
    doc.removeEventListener("toggle", onChange, true);
    doc.removeEventListener("close", onChange, true);
    win.removeEventListener("blur", onWindowBlur);
    win.removeEventListener("focus", onWindowFocus);
    if (internals && wrapper && internals.invoke === wrapper) internals.invoke = originalInvoke;
    disposed = true;
  };
}
