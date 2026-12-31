import {
  linkedListProjectDir,
  linkedReadFile,
  linkedWriteFile,
  listWorkspaceDir,
  readWorkspaceFile,
  writeWorkspaceFile,
  type WorkspaceDirEntry,
  type WorkspaceSheet,
} from "../ipc";

export async function listDirForPanel(
  hostId: string | null | undefined,
  root: string,
  relative: string | null,
): Promise<WorkspaceDirEntry[]> {
  if (hostId?.trim()) {
    const rows = await linkedListProjectDir({
      hostId: hostId.trim(),
      root,
      relative,
    });
    return rows.map((entry) => ({
      name: entry.name,
      relativePath: entry.relative_path,
      isDir: entry.is_dir,
    }));
  }
  return listWorkspaceDir({ root, relative });
}

export async function readFileForPanel(
  hostId: string | null | undefined,
  root: string,
  relative: string,
) {
  if (hostId?.trim()) {
    const file = await linkedReadFile({ hostId: hostId.trim(), root, relative });
    return {
      relativePath: file.relative_path,
      name: file.name,
      content: file.content,
      language: file.language,
      editable: file.editable,
      isImage: file.is_image,
      absolutePath: file.absolute_path,
      sheets: null as WorkspaceSheet[] | null,
      sizeBytes: file.size_bytes,
    };
  }
  return readWorkspaceFile({ root, relative });
}

export async function writeFileForPanel(
  hostId: string | null | undefined,
  root: string,
  relative: string,
  content: string,
): Promise<void> {
  if (hostId?.trim()) {
    await linkedWriteFile({ hostId: hostId.trim(), root, relative, content });
    return;
  }
  await writeWorkspaceFile({ root, relative, content });
}
