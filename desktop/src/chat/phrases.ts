import { t } from "../i18n";
import { closeMoreMenu } from "./more-menu";

const ON_KEY = "ad.ask.phrasesOn";
const LIST_KEY = "ad.ask.phrases";
const MAX_PHRASES = 12;
const MAX_PHRASE_CHARS = 200;

export const DEFAULT_PHRASES = [
  "先看这个项目，再告诉我现在最该做什么",
  "用我能看懂的话说明刚才改了什么",
  "先不要改文件，只告诉我问题和建议",
] as const;

export function phrasesEnabled(): boolean {
  try {
    const raw = localStorage.getItem(ON_KEY);
    if (raw == null || raw === "") return true;
    return raw !== "0" && raw !== "false";
  } catch {
    return true;
  }
}

export function setPhrasesEnabled(on: boolean): void {
  try {
    localStorage.setItem(ON_KEY, on ? "1" : "0");
  } catch {
    /* ignore */
  }
}

function cleanPhrase(text: string): string {
  return text.replace(/\s+/g, " ").trim().slice(0, MAX_PHRASE_CHARS);
}

export function readPhrases(): string[] {
  try {
    const raw = localStorage.getItem(LIST_KEY);
    if (!raw) return [...DEFAULT_PHRASES];
    const parsed = JSON.parse(raw) as unknown;
    if (!Array.isArray(parsed)) return [...DEFAULT_PHRASES];
    const next = parsed
      .filter((item): item is string => typeof item === "string")
      .map(cleanPhrase)
      .filter(Boolean)
      .slice(0, MAX_PHRASES);
    return next.length ? next : [...DEFAULT_PHRASES];
  } catch {
    return [...DEFAULT_PHRASES];
  }
}

export function writePhrases(phrases: string[]): void {
  const next = phrases.map(cleanPhrase).filter(Boolean).slice(0, MAX_PHRASES);
  try {
    localStorage.setItem(LIST_KEY, JSON.stringify(next.length ? next : [...DEFAULT_PHRASES]));
  } catch {
    /* ignore */
  }
}

export function addPhrase(text: string): string[] {
  const phrase = cleanPhrase(text);
  const current = readPhrases();
  if (!phrase || current.includes(phrase) || current.length >= MAX_PHRASES) return current;
  const next = [...current, phrase];
  writePhrases(next);
  return next;
}

export function removePhrase(text: string): string[] {
  const next = readPhrases().filter((item) => item !== text);
  writePhrases(next);
  return readPhrases();
}

/** Insert at the caret. The sentence stays in the box so it can still be edited. */
export function insertPhrase(prompt: HTMLTextAreaElement, phrase: string): void {
  const text = cleanPhrase(phrase);
  if (!text) return;
  const start = prompt.selectionStart ?? prompt.value.length;
  const end = prompt.selectionEnd ?? prompt.value.length;
  const before = prompt.value.slice(0, start);
  const after = prompt.value.slice(end);
  const padBefore = before && !/\s$/.test(before) ? " " : "";
  const padAfter = after && !/^\s/.test(after) ? " " : "";
  const inserted = `${padBefore}${text}${padAfter}`;
  prompt.value = `${before}${inserted}${after}`;
  const caret = before.length + inserted.length;
  prompt.focus();
  prompt.setSelectionRange(caret, caret);
  prompt.dispatchEvent(new Event("input", { bubbles: true }));
}

let phraseViewOpen = false;

function menuEl(): HTMLElement | null {
  return document.querySelector<HTMLElement>("#chat-phrase-menu");
}

function homeEl(): HTMLElement | null {
  return document.querySelector<HTMLElement>("#chat-add-home");
}

function buttonEl(): HTMLButtonElement | null {
  return document.querySelector<HTMLButtonElement>("#chat-phrase-open");
}

function backEl(): HTMLButtonElement | null {
  return document.querySelector<HTMLButtonElement>("#chat-phrase-back");
}

function showHome(): void {
  phraseViewOpen = false;
  const home = homeEl();
  const menu = menuEl();
  const button = buttonEl();
  if (home) home.hidden = false;
  if (menu) menu.hidden = true;
  button?.setAttribute("aria-expanded", "false");
}

function showPhraseView(): void {
  if (!phrasesEnabled()) {
    showHome();
    return;
  }
  phraseViewOpen = true;
  const home = homeEl();
  const menu = menuEl();
  const button = buttonEl();
  if (home) home.hidden = true;
  if (menu) menu.hidden = false;
  button?.setAttribute("aria-expanded", "true");
}

export function closePhraseMenu(): void {
  showHome();
}

export function phraseMenuOpen(): boolean {
  return phraseViewOpen;
}

export function paintPhraseMenu(): void {
  const wrap = document.querySelector<HTMLElement>("#chat-phrase-wrap");
  const menu = menuEl();
  const button = buttonEl();
  const back = backEl();
  if (!wrap || !menu || !button) return;
  const on = phrasesEnabled();
  wrap.hidden = !on;
  button.title = t("chat.phrasesOpen");
  button.setAttribute("aria-label", t("chat.phrasesOpen"));
  if (back) {
    back.title = t("chat.phrasesBack");
    back.setAttribute("aria-label", t("chat.phrasesBack"));
  }
  if (!on) {
    showHome();
    return;
  }
  menu.replaceChildren();
  if (back) menu.append(back);
  const heading = document.createElement("p");
  heading.className = "chat-more-kicker";
  heading.textContent = t("chat.phrasesOpen");
  menu.append(heading);
  for (const phrase of readPhrases()) {
    const item = document.createElement("button");
    item.type = "button";
    item.className = "chat-phrase-item";
    item.setAttribute("role", "menuitem");
    item.textContent = phrase;
    item.title = phrase;
    item.addEventListener("click", () => {
      const prompt = document.querySelector<HTMLTextAreaElement>("#chat-prompt");
      if (prompt) insertPhrase(prompt, phrase);
      closeMoreMenu();
    });
    menu.append(item);
  }
  if (phraseViewOpen) showPhraseView();
  else showHome();
}

export function bindPhraseMenu(): void {
  const button = buttonEl();
  const menu = menuEl();
  const back = backEl();
  if (!button || !menu || button.dataset.bound === "1") {
    paintPhraseMenu();
    return;
  }
  button.dataset.bound = "1";
  button.addEventListener("click", (event) => {
    event.preventDefault();
    event.stopPropagation();
    if (!phrasesEnabled()) return;
    paintPhraseMenu();
    showPhraseView();
  });
  back?.addEventListener("click", (event) => {
    event.preventDefault();
    event.stopPropagation();
    showHome();
    button.focus();
  });
  document.addEventListener(
    "keydown",
    (event) => {
      if (event.key !== "Escape" || !phraseViewOpen) return;
      event.stopPropagation();
      showHome();
      button.focus();
    },
    true,
  );
  paintPhraseMenu();
}
