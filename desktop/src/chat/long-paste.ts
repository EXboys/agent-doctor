export const LONG_PASTE_CHARS = 4000;
export const PASTE_INLINE_CHARS = 8000;

export function isLongPaste(text: string): boolean {
  return text.length > LONG_PASTE_CHARS;
}

export function isPastedTextPath(path: string): boolean {
  const normalized = path.replace(/\\/g, "/");
  return /\/pasted-texts\/paste-\d+\.txt$/i.test(normalized);
}

export function clipPastedText(text: string, max = PASTE_INLINE_CHARS): string {
  if (text.length <= max) return text;
  return `${text.slice(0, max)}\n…`;
}

export function pastedTextPromptBlock(name: string, text: string): string {
  return (
    `The user pasted a long text named ${name}. The beginning is here so it can be read even when the file itself is out of reach:\n\n` +
    `${clipPastedText(text)}\n\n` +
    "The full text is also in the attached file."
  );
}
