/**
 * Run from desktop/: node --import tsx tests/remove-project-ownership.test.ts
 */

function assert(cond: boolean, msg: string) {
  if (!cond) throw new Error(msg);
}

async function main() {
  const { settleOwnershipForRemovedWorkspace } = await import("../src/chat/session-workspace");
  const doc = {
    active: "alpha",
    workspaces: {
      alpha: { path: "/p/alpha" },
      beta: { path: "/p/beta" },
    },
  } as never;

  // Removing the active project: its chats are unpinned, others keep theirs.
  let sessions = [
    { workspaceName: "alpha" },
    { workspaceName: null as string | null },
    { workspaceName: "beta" },
  ];
  assert(settleOwnershipForRemovedWorkspace(sessions, "alpha", doc), "changed");
  assert(sessions[0]!.workspaceName == null, "removed project's chat is unpinned");
  assert(sessions[1]!.workspaceName == null, "implicit chat of removed active project is unpinned");
  assert(sessions[2]!.workspaceName === "beta", "other project's chat untouched");

  // Removing a non-active project: implicit chats are pinned to the active one
  // so a later change of `active` cannot move them.
  sessions = [
    { workspaceName: "beta" },
    { workspaceName: null as string | null },
    { workspaceName: "alpha" },
  ];
  settleOwnershipForRemovedWorkspace(sessions, "beta", doc);
  assert(sessions[0]!.workspaceName == null, "removed beta chat is unpinned");
  assert(sessions[1]!.workspaceName === "alpha", "implicit chat frozen to alpha");
  assert(sessions[2]!.workspaceName === "alpha", "alpha chat untouched");

  console.log("remove-project-ownership: ok");
}

main().catch((error) => {
  console.error(error);
  process.exit(1);
});
