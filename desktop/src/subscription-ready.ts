import { listSubscriptionPool, nativeAccountStatus } from "./ipc";

export function poolRowCovers(runtimeId: string, runtime: string): boolean {
  if (runtimeId !== "claude-code" && runtimeId !== "codex") {
    return false;
  }
  const value = runtime.trim();
  return value === "" || value === runtimeId;
}

/**
 * This agent can run without a pasted key: its own subscription is signed in,
 * or a team-pool account for it is still enabled.
 */
export async function runtimeHasUsableSubscription(runtimeId: string): Promise<boolean> {
  const [accounts, pool] = await Promise.all([
    nativeAccountStatus(false).catch(() => null),
    listSubscriptionPool().catch(() => []),
  ]);
  if (accounts?.rows.some((row) => row.runtime_id === runtimeId && row.logged_in)) {
    return true;
  }
  return pool.some((row) => !row.disabled && poolRowCovers(runtimeId, row.runtime));
}
