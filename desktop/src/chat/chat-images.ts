import { convertFileSrc } from "@tauri-apps/api/core";
import { findWorkspacePath, resolveChatImage } from "../ipc";
import { fileLinkRoot } from "./file-links";

const RASTER = new Set(["png", "jpg", "jpeg", "gif", "webp", "bmp"]);
const VIDEO = new Set(["mp4", "webm", "mov", "m4v"]);

export function looksLikeRemoteImage(src: string): boolean {
  return /^(https?:|data:|blob:)/i.test(src.trim());
}

export function looksLikeRasterImage(src: string): boolean {
  const name = src.trim().split(/[\\/]/).pop() ?? "";
  const dot = name.lastIndexOf(".");
  if (dot < 0) return false;
  return RASTER.has(name.slice(dot + 1).toLowerCase());
}

export function chatImageAllowed(src: string): boolean {
  const value = normalizeMediaQuery(src);
  if (!value || looksLikeRemoteImage(value) || value.toLowerCase().endsWith(".svg")) return false;
  return looksLikeRasterImage(value) || looksLikeVideo(value);
}

function extensionOf(src: string): string {
  const name = src.trim().split(/[\\/]/).pop() ?? "";
  const dot = name.lastIndexOf(".");
  return dot < 0 ? "" : name.slice(dot + 1).toLowerCase();
}

export function looksLikeVideo(src: string): boolean {
  return VIDEO.has(extensionOf(src));
}

/** `<path>` from Markdown and `file://` links both name a local file. */
export function normalizeMediaQuery(query: string): string {
  let value = query.trim();
  if (value.startsWith("<") && value.endsWith(">")) value = value.slice(1, -1).trim();
  if (value.startsWith("&lt;") && value.endsWith("&gt;")) value = value.slice(4, -4).trim();
  if (/^file:\/\//i.test(value)) {
    value = value.replace(/^file:\/\/(localhost)?/i, "");
    try {
      value = decodeURIComponent(value);
    } catch {
      // Keep the raw text when it is not valid percent-encoding.
    }
    if (/^\/[a-zA-Z]:[\\/]/.test(value)) value = value.slice(1);
  }
  return value;
}

function absoluteFromQuery(root: string, query: string): string {
  const value = query.trim();
  if (value.startsWith("/") || /^[a-zA-Z]:[\\/]/.test(value) || value.startsWith("~/")) return value;
  const base = root.replace(/\/+$/, "");
  return `${base}/${value.replace(/^\.\//, "")}`;
}

function fallbackText(node: HTMLElement, text: string): void {
  if (node.isConnected) node.replaceWith(document.createTextNode(text));
}

/** Swap a video placeholder for an inline player once the backend allows the file. */
function showVideo(placeholder: HTMLImageElement, allowed: string, label: string): void {
  const video = document.createElement("video");
  video.className = "chat-reply-video";
  video.controls = true;
  video.playsInline = true;
  video.preload = "metadata";
  video.setAttribute("aria-label", label || "视频");
  video.dataset.chatVideoPath = allowed;
  video.src = convertFileSrc(allowed);
  video.addEventListener("error", () => fallbackText(video, label || "这个视频打不开"));
  placeholder.replaceWith(video);
}

/** Show only local pictures and videos that the backend accepts. */
export async function paintChatImages(container: HTMLElement): Promise<void> {
  const root = fileLinkRoot();
  const project = root && root !== "—" && root !== "/" ? root : "";
  const images = [...container.querySelectorAll<HTMLImageElement>("img.chat-reply-image[data-chat-image]")];
  for (const img of images) {
    const query = normalizeMediaQuery(img.dataset.chatImage ?? "");
    const video = looksLikeVideo(query);
    const missing = img.alt || (video ? "这个视频打不开" : query);
    if (!chatImageAllowed(query)) {
      fallbackText(img, img.alt || query);
      continue;
    }
    let candidate = absoluteFromQuery(project || "/", query);
    try {
      if (project && !candidate.startsWith("~/")) {
        const match = await findWorkspacePath({ root: project, query });
        if (match) {
          candidate = match.external || match.relativePath.startsWith("/")
            ? match.relativePath
            : `${project.replace(/\/+$/, "")}/${match.relativePath}`;
        }
      }
      const allowed = await resolveChatImage({ project, path: candidate });
      if (!allowed || !img.isConnected) {
        if (!allowed) fallbackText(img, missing);
        continue;
      }
      if (video) {
        showVideo(img, allowed, img.alt);
        continue;
      }
      img.src = convertFileSrc(allowed);
      img.dataset.chatImagePath = allowed;
    } catch {
      fallbackText(img, missing);
    }
  }
}
