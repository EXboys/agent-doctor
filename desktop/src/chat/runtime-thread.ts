import type { ChatSession } from "./types";

/** Status phase that carries the runtime thread id. Not shown in the chat. */
export const RUNTIME_THREAD_PHASE = "runtime_thread";

/** Remember the thread as soon as the runtime names it, so a close mid-turn can still resume. */
export function rememberRuntimeThread(session: ChatSession | undefined, threadId: string): boolean {
  const id = threadId.trim();
  if (!session || !id || session.runtimeThreadId === id) return false;
  session.runtimeThreadId = id;
  return true;
}
