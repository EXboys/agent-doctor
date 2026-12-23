import { convertFileSrc } from "@tauri-apps/api/core";
import { findWorkspacePath, resolveChatImage } from "../ipc";
import { fileLinkRoot } from "./file-links";

const RASTER = new Set(["png", "jpg", "jpeg", "gif", "webp", "bmp"]);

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
  const value = src.trim();
  if (!value || looksLikeRemoteImage(value) || value.toLowerCase().endsWith(".svg")) return false;
  return looksLikeRasterImage(value);
}

function absoluteFromQuery(root: string, query: string): string {
  const value = query.trim();
  if (value.startsWith("/") || /^[a-zA-Z]:[\\/]/.test(value) || value.startsWith("~/")) return value;
  const base = root.replace(/\/+$/, "");
  return `${base}/${value.replace(/^\.\//, "")}`;
}

/** Show only local raster pictures that the backend accepts. */
export async function paintChatImages(container: HTMLElement): Promise<void> {
  const root = fileLinkRoot();
  const project = root && root !== "—" && root !== "/" ? root : "";
  const images = [...container.querySelectorAll<HTMLImageElement>("img.chat-reply-image[data-chat-image]")];
  for (const img of images) {
    const query = img.dataset.chatImage?.trim() ?? "";
    if (!chatImageAllowed(query)) {
      img.replaceWith(document.createTextNode(img.alt || query));
      continue;
    }
    let candidate = absoluteFromQuery(project || "/", query);
    try {
      if (project) {
        const match = await findWorkspacePath({ root: project, query });
        if (match) {
          candidate = match.external || match.relativePath.startsWith("/")
            ? match.relativePath
            : `${project.replace(/\/+$/, "")}/${match.relativePath}`;
        }
      }
      const allowed = await resolveChatImage({ project, path: candidate });
      if (!allowed || !img.isConnected) {
        if (img.isConnected) img.replaceWith(document.createTextNode(img.alt || query));
        continue;
      }
      img.src = convertFileSrc(allowed);
      img.dataset.chatImagePath = allowed;
    } catch {
      if (img.isConnected) img.replaceWith(document.createTextNode(img.alt || query));
    }
  }
}
