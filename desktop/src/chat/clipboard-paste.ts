import { isLongPaste } from "./long-paste";

export type ClipboardPastePlan =
  | { kind: "files"; paths: string[]; text: string }
  | { kind: "images" }
  | { kind: "long-text"; text: string }
  | { kind: "text" };

/** Paths a paste event already named, plus path-looking text from Finder or Explorer. */
export function pathsFromPasteText(text: string): string[] {
  const lines = text
    .replace(/\r\n/g, "\n")
    .split("\n")
    .map((line) => line.trim())
    .filter(Boolean);
  if (lines.length === 0) return [];
  const paths: string[] = [];
  for (const line of lines) {
    const path = localPathFromPasteLine(line);
    if (!path) return [];
    paths.push(path);
  }
  return paths;
}

export function pathsFromUriList(uriList: string): string[] {
  const paths: string[] = [];
  for (const line of uriList.replace(/\r\n/g, "\n").split("\n")) {
    const trimmed = line.trim();
    if (!trimmed || trimmed.startsWith("#")) continue;
    const path = localPathFromPasteLine(trimmed);
    if (path) paths.push(path);
  }
  return paths;
}

export function pathsFromFileList(
  files: ArrayLike<{ path?: string } | File> | null | undefined,
): string[] {
  if (!files) return [];
  const paths: string[] = [];
  for (const file of Array.from(files)) {
    const path = "path" in file ? String(file.path ?? "").trim() : "";
    if (path) paths.push(path);
  }
  return paths;
}

export function planClipboardPaste(input: {
  text: string;
  uriList?: string;
  filePaths?: string[];
  hasFilesType?: boolean;
  hasImage: boolean;
}): ClipboardPastePlan {
  const text = input.text ?? "";
  const paths = uniquePaths([
    ...(input.filePaths ?? []),
    ...pathsFromUriList(input.uriList ?? ""),
    ...pathsFromPasteText(text),
  ]);
  if (paths.length > 0 || input.hasFilesType) {
    return { kind: "files", paths, text };
  }
  // A screenshot has a picture and no words. Copying a sentence can also put a
  // picture on the clipboard; the words are what the person meant to paste.
  if (input.hasImage && !text.trim()) {
    return { kind: "images" };
  }
  if (isLongPaste(text)) {
    return { kind: "long-text", text };
  }
  return { kind: "text" };
}

function stripWrappingQuotes(value: string): string {
  if (value.length >= 2) {
    const first = value[0];
    const last = value[value.length - 1];
    if ((first === '"' && last === '"') || (first === "'" && last === "'")) {
      return value.slice(1, -1).trim();
    }
  }
  return value;
}

function localPathFromPasteLine(line: string): string | null {
  const unquoted = stripWrappingQuotes(line.trim());
  const filePath = pathFromFileUrl(unquoted);
  if (filePath) return filePath;
  if (looksLikeLocalPath(unquoted)) return unquoted;
  return null;
}

/** True when clipboard plain text is only the bare filename(s) of `paths` (e.g. Finder/Explorer copy). */
export function textMatchesFileNames(text: string, paths: readonly string[]): boolean {
  const lines = text
    .replace(/\r\n/g, "\n")
    .split("\n")
    .map((line) => stripWrappingQuotes(line.trim()))
    .filter(Boolean);
  if (lines.length === 0 || lines.length !== paths.length) return false;
  const baseNames = new Set(
    paths.map((p) => p.replace(/[\\/]+$/, "").split(/[\\/]/).pop()?.toLowerCase() ?? ""),
  );
  return lines.every((line) => baseNames.has(line.toLowerCase()));
}

function pathFromFileUrl(line: string): string | null {
  if (!/^file:/i.test(line)) return null;
  try {
    const url = new URL(line);
    if (url.protocol !== "file:") return null;
    let path = decodeURIComponent(url.pathname);
    if (/^\/[a-zA-Z]:\//.test(path)) path = path.slice(1);
    return path || null;
  } catch {
    return null;
  }
}

function looksLikeLocalPath(value: string): boolean {
  if (!value || value.includes("\0")) return false;
  if (value.startsWith("/")) return true;
  if (/^[a-zA-Z]:[\\/]/.test(value)) return true;
  if (value.startsWith("\\\\")) return true;
  return false;
}

function uniquePaths(paths: string[]): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const path of paths) {
    const trimmed = path.trim();
    if (!trimmed || seen.has(trimmed)) continue;
    seen.add(trimmed);
    out.push(trimmed);
  }
  return out;
}
