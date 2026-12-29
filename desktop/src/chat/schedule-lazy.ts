/**
 * Lazy entry for the Assistants / Schedule subsystem (`./schedule`).
 * Keeps ~10 schedule/proactive/roles modules out of the initial chat bundle
 * while ensuring clicking `#chat-schedule-open` works immediately and
 * background proactive timers hydrate shortly after first paint.
 */

type ScheduleModule = typeof import("./schedule");
export type ScheduleDeps = Parameters<ScheduleModule["bindSchedule"]>[0];

let loadedModule: ScheduleModule | null = null;
let loadPromise: Promise<ScheduleModule> | null = null;
let boundDeps: ScheduleDeps | null = null;
let boundOnce = false;

function ensureLoaded(): Promise<ScheduleModule> {
  if (loadedModule) return Promise.resolve(loadedModule);
  loadPromise ??= import("./schedule").then((mod) => {
    loadedModule = mod;
    if (boundDeps && !boundOnce) {
      boundOnce = true;
      mod.bindSchedule(boundDeps);
    }
    return mod;
  });
  return loadPromise;
}

export function bindScheduleLazy(deps: ScheduleDeps): void {
  boundDeps = deps;
  const openBtn = document.querySelector<HTMLButtonElement>("#chat-schedule-open");
  if (openBtn && openBtn.dataset.scheduleLazyBound !== "1") {
    openBtn.dataset.scheduleLazyBound = "1";
    openBtn.addEventListener("click", () => {
      if (loadedModule) return;
      void ensureLoaded().then(() => {
        // Re-trigger click once bound so the user's very first click opens the page.
        openBtn.click();
      });
    });
  }
  // Hydrate in the background after first paint so scheduled plans & cloud sync stay live.
  window.setTimeout(() => {
    void ensureLoaded();
  }, 800);
}

export function syncScheduleLabelsLazy(): void {
  loadedModule?.syncScheduleLabels();
}

export function refreshProactiveSurfacesLazy(): void {
  if (loadedModule) {
    loadedModule.refreshProactiveSurfaces();
  } else if (boundDeps) {
    void ensureLoaded().then((mod) => mod.refreshProactiveSurfaces());
  }
}
