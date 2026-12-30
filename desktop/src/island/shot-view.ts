import { SHOT_CAP, SHOT_CHIPS, actionsEl, detailEl, islandHooks, islandState, root, scrollHintEl, shotCardEl } from "./state";
import type { IslandFeedRow } from "./state";
import { t } from "../i18n";
import { appendReplyField, fitReplyField, sendArrowIcon, setHover, showError, showSendResult } from "./ask-view";
import { appendReply, applyFocusChrome } from "./feed-view";
import { islandClaimKeyboard, islandClearShot, islandForgetShot, islandOpenSession, islandSendText, islandShotPreview, startRegionCapture } from "../ipc";
import { convertFileSrc } from "@tauri-apps/api/core";

export function shotTarget(): IslandFeedRow | null {
  const sessionId = islandState.shot?.sessionId ?? "";
  if (!sessionId) return islandState.lastRows.find((row) => row.current) ?? null;
  return islandState.lastRows.find((row) => row.id === sessionId) ?? null;
}

export function shotDestination(): string {
  const agent = shotTarget()?.agent;
  return agent ? t("island.shotTo", { agent }) : t("island.shotToCurrent");
}

/** The send control sits beside “先不发”, so the field stays a field. */
export function markShotSend(send: HTMLElement): void {
  const field = send.closest("#island-shot-card")?.querySelector<HTMLInputElement | HTMLTextAreaElement>(".island-reply");
  const ready = (field?.value.trim().length ?? 0) > 0;
  const label = shotDestination();
  send.classList.add("island-shot-send");
  send.classList.toggle("is-ready", ready);
  send.toggleAttribute("disabled", !ready);
  const text = send.querySelector("span");
  if (text && send.querySelector("svg") && text.textContent === label) return;
  const span = document.createElement("span");
  span.textContent = label;
  send.replaceChildren(sendArrowIcon(), span);
}

export function shotReplyText(): string {
  if (!islandState.shot || islandState.shot.phase !== "sent") return "";
  const row = shotTarget();
  if (!row) return "";
  const asked = islandState.shot.text.trim();
  const sent = row.sent.trim();
  const ready = row.working || sent === asked || (asked.length > 24 && sent.startsWith(asked.slice(0, 24)));
  if (!ready) return "";
  return row.spoken.trim();
}

export function paintShotReply(host: HTMLElement): void {
  if (!islandState.shot) return;
  const reply = shotReplyText();
  const waiting =
    islandState.shot.status === "queued"
      ? t("island.queued")
      :     islandState.shot.status === "busy"
      ? t("island.busyOther")
      : t(islandState.shot.paths.length > 1 ? "island.shotLookingMany" : "island.shotLooking");
  const sig = `${islandState.shot.status}\u0001${reply}\u0001${islandState.expandedReplyId === "shot" ? "1" : "0"}\u0001${waiting}`;
  if (host.dataset.sig === sig) return;
  host.dataset.sig = sig;
  host.replaceChildren();
  if (reply) {
    appendReply(host, "shot", reply);
    return;
  }
  const line = document.createElement("p");
  line.className = "island-shot-waiting";
  line.textContent = waiting;
  host.append(line);
}

export function shotKey(paths: string[]): string {
  return paths.join("\n");
}

export function rememberShotDraft(): void {
  const field = shotCardEl?.querySelector<HTMLInputElement | HTMLTextAreaElement>(".island-reply");
  if (islandState.shot && field) islandState.shot.text = field.value;
}

export function dismissShot(): void {
  islandState.shot = null;
  islandState.shotZoomedPath = "";
  islandState.shotError = "";
  if (islandState.lastView) islandHooks.render(islandState.lastView);
  else renderShotCard();
  void islandClearShot().catch(() => {});
}

export function removeShotPath(path: string): void {
  if (!islandState.shot || islandState.shot.phase !== "compose") return;
  const next = islandState.shot.paths.filter((item) => item !== path);
  if (next.length === 0) {
    dismissShot();
    return;
  }
  islandState.shot.paths = next;
  if (islandState.shotZoomedPath === path) islandState.shotZoomedPath = "";
  void islandForgetShot(path).catch(() => {});
  islandState.reportedHeight = 0;
  if (islandState.lastView) islandHooks.render(islandState.lastView);
  else renderShotCard();
}

export function startAnotherShot(): void {
  rememberShotDraft();
  if ((islandState.shot?.paths.length ?? 0) >= SHOT_CAP) {
    islandState.shotError = t("island.shotLimit");
    if (islandState.lastView) islandHooks.render(islandState.lastView);
    else renderShotCard();
    return;
  }
  islandState.pointerInside = false;
  void startRegionCapture().catch((error) => {
    showError(error);
  });
}

export function sendShot(text: string, shown: string): void {
  if (!islandState.shot || islandState.shot.phase !== "compose" || islandState.shotSending || islandState.shot.paths.length === 0) return;
  const paths = [...islandState.shot.paths];
  const key = shotKey(paths);
  const sessionId = shotTarget()?.id ?? "";
  islandState.shot.text = text;
  islandState.shot.shown = shown || text;
  islandState.shot.sessionId = sessionId;
  islandState.shot.phase = "sent";
  islandState.shot.status = "sent";
  islandState.shotError = "";
  islandState.shotSending = true;
  if (islandState.lastView) islandHooks.render(islandState.lastView);
  else renderShotCard();
  void islandSendText(sessionId, text, paths)
    .catch(() => {
      if (!islandState.shot || shotKey(islandState.shot.paths) !== key) return;
      islandState.shot.phase = "compose";
      islandState.shot.status = "failed";
      islandState.shotError = t("island.failed");
      if (islandState.lastView) islandHooks.render(islandState.lastView);
      else renderShotCard();
    })
    .finally(() => {
      islandState.shotSending = false;
    });
}

export function noteShotSendResult(status: string, sessionId: string): void {
  if (!islandState.shot || islandState.shot.phase !== "sent") {
    showSendResult(status);
    return;
  }
  if (sessionId) islandState.shot.sessionId = sessionId;
  if (status === "failed" || status === "busy") {
    islandState.shot.phase = "compose";
    islandState.shot.status = status === "busy" ? "busy" : "failed";
    islandState.shotError = status === "busy" ? t("island.busyOther") : t("island.failed");
  } else {
    islandState.shot.status = status === "queued" ? "queued" : "sent";
    islandState.shotError = "";
  }
  if (islandState.lastView) islandHooks.render(islandState.lastView);
  else renderShotCard();
}

export function acceptIslandShot(path: string): void {
  const next = path.trim();
  if (!next) {
    if (!islandState.shot) return;
    islandState.shot = null;
    islandState.shotZoomedPath = "";
    islandState.shotError = "";
    if (islandState.lastView) islandHooks.render(islandState.lastView);
    else renderShotCard();
    return;
  }
  if (islandState.shot?.phase === "compose" && islandState.shot.paths.includes(next)) return;
  if (islandState.shot?.phase === "compose") {
    if (islandState.shot.paths.length >= SHOT_CAP) {
      islandState.shotError = t("island.shotLimit");
      setHover(true, true);
      if (islandState.lastView) islandHooks.render(islandState.lastView);
      else renderShotCard();
      return;
    }
    islandState.shotError = "";
    islandState.shot.paths = [...islandState.shot.paths, next];
    setHover(true, true);
    if (islandState.lastView) islandHooks.render(islandState.lastView);
    else renderShotCard();
    return;
  }
  islandState.shotError = "";
  islandState.shotZoomedPath = "";
  islandState.shot = { paths: [next], phase: "compose", text: "", shown: "", sessionId: "", status: "" };
  setHover(true, true);
  if (islandState.lastView) islandHooks.render(islandState.lastView);
  else renderShotCard();
}

export function acceptIslandShots(paths: string[]): void {
  const next = paths.map((path) => path.trim()).filter(Boolean).slice(0, SHOT_CAP);
  if (next.length === 0) return;
  if (islandState.shot?.phase === "compose" && shotKey(islandState.shot.paths) === shotKey(next)) return;
  islandState.shotError = "";
  islandState.shotZoomedPath = "";
  islandState.shot = { paths: next, phase: "compose", text: islandState.shot?.text ?? "", shown: "", sessionId: "", status: "" };
  setHover(true, true);
  if (islandState.lastView) islandHooks.render(islandState.lastView);
  else renderShotCard();
}

export function acceptIslandShotSent(payload: { path?: string; text?: string; sessionId?: string }): void {
  const path = payload.path?.trim() ?? "";
  const text = payload.text?.trim() ?? "";
  if (!path || !text) return;
  const same = Boolean(islandState.shot?.paths.includes(path));
  const paths = same && islandState.shot ? [...islandState.shot.paths] : [path];
  const shown = same && islandState.shot?.shown ? islandState.shot.shown : text;
  const sessionId = payload.sessionId?.trim() || islandState.shot?.sessionId || "";
  islandState.shot = {
    paths,
    phase: "sent",
    text,
    shown,
    sessionId,
    status: same && islandState.shot?.status ? islandState.shot.status : "sent",
  };
  setHover(true, true);
  if (islandState.lastView) islandHooks.render(islandState.lastView);
  else renderShotCard();
}

export function mountShotPictures(parent: HTMLElement, paths: string[]): void {
  const strip = document.createElement("div");
  strip.className = "island-shot-strip";
  if (paths.length > 1) strip.classList.add("is-many");
  for (const path of paths) {
    const image = document.createElement("img");
    image.className = "island-shot-thumb";
    image.alt = "";
    image.dataset.path = path;
    try {
      image.src = convertFileSrc(path);
    } catch {
      /* The preview below still draws the picture. */
    }
    image.addEventListener("load", () => {
      islandState.reportedHeight = 0;
      islandHooks.reportHeight();
    });
    strip.append(image);
    void islandShotPreview(path)
      .then((data) => {
        if (!data.startsWith("data:image/") || !islandState.shot?.paths.includes(path)) return;
        if (image.isConnected && image.src !== data) image.src = data;
      })
      .catch(() => {});
  }
  parent.append(strip);
}

export function toggleShotZoom(path: string): void {
  islandState.shotZoomedPath = islandState.shotZoomedPath === path ? "" : path;
  if (!shotCardEl) return;
  for (const frame of shotCardEl.querySelectorAll<HTMLElement>(".island-shot-frame")) {
    const zoomed = frame.dataset.path === islandState.shotZoomedPath;
    frame.classList.toggle("is-zoomed", zoomed);
    frame.querySelector(".island-shot-zoom")?.setAttribute("aria-label", t(zoomed ? "island.shotHide" : "island.shotZoom"));
  }
  islandState.reportedHeight = 0;
  requestAnimationFrame(() => islandHooks.reportHeight());
}

/** Click a picture to see it larger. 「不看了」 drops that picture. */
export function ensureShotFrames(): void {
  if (!shotCardEl) return;
  for (const image of shotCardEl.querySelectorAll<HTMLImageElement>(".island-shot-thumb")) {
    const path = image.dataset.path ?? "";
    if (!path) continue;
    let frame = image.closest(".island-shot-frame");
    if (!(frame instanceof HTMLElement)) {
      const created = document.createElement("div");
      created.className = "island-shot-frame";
      created.dataset.path = path;
      const zoom = document.createElement("button");
      zoom.type = "button";
      zoom.className = "island-shot-zoom";
      zoom.setAttribute("aria-label", t("island.shotZoom"));
      image.replaceWith(created);
      zoom.append(image);
      zoom.addEventListener("click", () => toggleShotZoom(path));
      if (islandState.shot?.phase === "compose") {
        const remove = document.createElement("button");
        remove.type = "button";
        remove.className = "island-shot-remove";
        remove.textContent = t("island.shotRemove");
        remove.addEventListener("click", (event) => {
          event.stopPropagation();
          removeShotPath(path);
        });
        created.append(zoom, remove);
      } else {
        created.append(zoom);
      }
      frame = created;
    }
    const zoomed = islandState.shotZoomedPath === path;
    frame.classList.toggle("is-zoomed", zoomed);
    frame.querySelector(".island-shot-zoom")?.setAttribute("aria-label", t(zoomed ? "island.shotHide" : "island.shotZoom"));
  }
}

export function buildShotCard(): void {
  if (!shotCardEl || !islandState.shot) return;
  shotCardEl.replaceChildren();
  shotCardEl.dataset.path = shotKey(islandState.shot.paths);
  shotCardEl.dataset.phase = islandState.shot.phase;
  mountShotPictures(shotCardEl, islandState.shot.paths);
  if (islandState.shot.phase === "compose") {
    const chips = document.createElement("div");
    chips.className = "island-shot-chips";
    for (const chip of SHOT_CHIPS) {
      const button = document.createElement("button");
      button.type = "button";
      button.className = "island-shot-chip";
      button.textContent = t(chip.label);
      button.addEventListener("click", () => sendShot(t(chip.prompt), t(chip.label)));
      chips.append(button);
    }
    shotCardEl.append(chips);
    const field = appendReplyField(
      shotCardEl,
      t(islandState.shot.paths.length > 1 ? "island.shotAskMany" : "island.shotAsk"),
      false,
      (text) => {
        sendShot(text, text);
      },
    );
    const send = field.parentElement?.querySelector<HTMLElement>(".island-send");
    const bar = document.createElement("div");
    bar.className = "island-shot-bar";
    const side = document.createElement("div");
    side.className = "island-shot-bar-side";
    const dismiss = document.createElement("button");
    dismiss.type = "button";
    dismiss.className = "island-shot-dismiss";
    dismiss.textContent = t("island.shotDismiss");
    dismiss.addEventListener("click", () => dismissShot());
    const add = document.createElement("button");
    add.type = "button";
    add.className = "island-shot-add";
    add.textContent = t("island.shotAdd");
    add.addEventListener("click", () => startAnotherShot());
    side.append(dismiss, add);
    if (send) {
      field.addEventListener("input", () => {
        rememberShotDraft();
        markShotSend(send);
        islandState.reportedHeight = 0;
        islandHooks.reportHeight();
      });
      bar.append(side, send);
    } else {
      bar.append(side);
    }
    window.requestAnimationFrame(() => {
      void islandClaimKeyboard().finally(() => field.focus());
    });
    if (islandState.shot.text) {
      field.value = islandState.shot.text;
      field.closest(".island-compose")?.classList.add("is-ready");
      if (field instanceof HTMLTextAreaElement) fitReplyField(field);
    }
    if (send) markShotSend(send);
    shotCardEl.append(bar);
    return;
  } else {
    const asked = document.createElement("div");
    asked.className = "island-msg-you";
    asked.textContent = islandState.shot.shown || islandState.shot.text;
    const reply = document.createElement("div");
    reply.className = "island-shot-reply";
    shotCardEl.append(asked, reply);
    paintShotReply(reply);
  }
  const dismiss = document.createElement("button");
  dismiss.type = "button";
  dismiss.className = "island-shot-dismiss";
  dismiss.textContent = t("island.shotHide");
  dismiss.addEventListener("click", () => dismissShot());
  shotCardEl.append(dismiss);
}

/** The picture question is the whole card. The conversation list stays out of it. */
export function applyShotLayout(): void {
  const on = Boolean(islandState.shot);
  if ((root?.classList.contains("is-shot") ?? false) !== on) islandState.reportedHeight = 0;
  root?.classList.toggle("is-shot", on);
  const frame = detailEl?.closest(".island-read-frame");
  if (frame instanceof HTMLElement) frame.hidden = on;
  if (actionsEl) actionsEl.hidden = on;
  if (on && scrollHintEl) scrollHintEl.hidden = true;
  applyFocusChrome();
}

export function renderShotCard(): void {
  if (!shotCardEl) return;
  applyShotLayout();
  if (!islandState.shot) {
    shotCardEl.hidden = true;
    shotCardEl.replaceChildren();
    shotCardEl.dataset.path = "";
    shotCardEl.dataset.phase = "";
    return;
  }
  shotCardEl.hidden = false;
  const built = shotCardEl.dataset.path === shotKey(islandState.shot.paths) && shotCardEl.dataset.phase === islandState.shot.phase;
  if (!built) {
    islandState.shotZoomedPath = "";
    buildShotCard();
    islandState.reportedHeight = 0;
  }
  ensureShotFrames();
  const send = shotCardEl.querySelector<HTMLElement>(".island-send");
  if (send) markShotSend(send);
  if (islandState.shot.phase === "sent") {
    const host = shotCardEl.querySelector<HTMLElement>(".island-shot-reply");
    if (host) paintShotReply(host);
    ensureShotOpen();
  }
}

export function ensureShotOpen(): void {
  if (!shotCardEl || islandState.shot?.phase !== "sent") return;
  const id = islandState.shot.sessionId || shotTarget()?.id || "";
  const existing = shotCardEl.querySelector<HTMLButtonElement>(".island-more");
  if (!id) {
    existing?.remove();
    return;
  }
  if (existing) return;
  const more = document.createElement("button");
  more.type = "button";
  more.className = "island-more";
  more.textContent = t("island.more");
  more.addEventListener("click", () => {
    const sessionId = islandState.shot?.sessionId || shotTarget()?.id || "";
    if (sessionId) void islandOpenSession(sessionId);
  });
  shotCardEl.querySelector(".island-shot-dismiss")?.before(more);
}
