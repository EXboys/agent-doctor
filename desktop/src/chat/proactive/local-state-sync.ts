/**
 * One-shot hydration coordinator syncing proactive local business state
 * (dispatch ledger + schedule bindings) with Rust SQLite (`settings.db`).
 */

import { proactiveLocalStateGet } from "../../ipc";
import { hydrateDispatchLedgerFromDb } from "./dispatch-ledger";
import { hydrateScheduleBindingsFromDb } from "./schedule-bindings";

let hydratePromise: Promise<void> | null = null;

export function hydrateProactiveLocalState(onHydrated?: () => void): Promise<void> {
  if (hydratePromise) return hydratePromise;
  hydratePromise = proactiveLocalStateGet()
    .then((state) => {
      hydrateDispatchLedgerFromDb(state.dispatchLedger ?? []);
      hydrateScheduleBindingsFromDb(state.scheduleBindings ?? {});
      onHydrated?.();
    })
    .catch(() => {
      // Allow retry if initial IPC call failed before backend finished booting.
      hydratePromise = null;
    });
  return hydratePromise;
}
