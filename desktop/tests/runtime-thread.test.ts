/**
 * Run from desktop/: node --import tsx tests/runtime-thread.test.ts
 */

function assert(cond: boolean, msg: string) {
  if (!cond) throw new Error(msg);
}

async function main() {
  const { rememberRuntimeThread, RUNTIME_THREAD_PHASE } = await import("../src/chat/runtime-thread.ts");
  assert(RUNTIME_THREAD_PHASE === "runtime_thread", "phase name stays stable for the window");

  const session = { id: "s1", runtimeThreadId: null as string | null };
  assert(rememberRuntimeThread(session as never, "  thread-1  "), "first id is saved");
  assert(session.runtimeThreadId === "thread-1", "id is trimmed");
  assert(!rememberRuntimeThread(session as never, "thread-1"), "same id is not rewritten");
  assert(rememberRuntimeThread(session as never, "thread-2"), "a fresh id replaces the old one");
  assert(session.runtimeThreadId === "thread-2", "fresh id is kept");
  assert(!rememberRuntimeThread(undefined, "thread-3"), "missing session is ignored");
  assert(!rememberRuntimeThread(session as never, "   "), "blank id is ignored");

  console.log("runtime-thread ok");
}

main().catch((error) => {
  console.error(error);
  process.exit(1);
});
