import { listen } from "@tauri-apps/api/event";

export function installBootDebugHooks(): void {
  // TEMP(ad-debug): the boot self-test below auto-sends doctor turns, so it only
  // runs when armed. The ask window cannot take a query string (blank-window
  // bug), so arming is a localStorage flag plus an event from the main window,
  // which reads ?ad-debug=1 on its own URL.
  let adDebugArmed =
    new URLSearchParams(window.location.search).get("ad-debug") === "1" ||
    localStorage.getItem("ad.debug.auto") === "1";
  window.addEventListener("storage", (event) => {
    if (event.key === "ad.debug.auto" && event.newValue === "1") adDebugArmed = true;
  });
  void listen("ad-debug-arm", () => {
    adDebugArmed = true;
  });

  // TEMP(ad-debug): auto-run one doctor turn on boot; dumps the post-turn DOM.
  if (import.meta.env.DEV) {
    window.setTimeout(async () => {
      if (!adDebugArmed) return;
      try {
        const { emit } = await import("@tauri-apps/api/event");
        const { adDebug } = await import("../ipc");
        await adDebug("boot: auto-send doctor turn");
        await emit("island-send-text", { text: "随机操作2下电脑，不要太多次数" });
      } catch (error) {
        console.error("[ad-debug] auto-send failed", error);
      }
    }, 6000);
  }

  // Field diagnostics for installed betas: with the devtools feature enabled,
  // the inspector opens on release builds too. __AD_DUMP writes the current
  // session store plus transcript DOM to /tmp/ad-session-dump.json; the perf
  // probe exposes __AD_PERF.report() for the long-frame ring.
  (window as Window & { __AD_DUMP?: () => Promise<string> }).__AD_DUMP = async (): Promise<string> => {
    const { adDebugDump } = await import("../ipc");
    await adDebugDump(document.querySelector(".chat-log")?.outerHTML ?? "");
    return "/tmp/ad-session-dump.json";
  };

  // TEMP(ad-debug): dump the transcript structure on boot.
  if (import.meta.env.DEV) {
    window.setTimeout(async () => {
      if (!adDebugArmed) return;
      try {
        const { adDebug } = await import("../ipc");
        const logEl = document.querySelector(".chat-log");
        if (!logEl) return void adDebug("boot: no .chat-log");
        const shapes = [...logEl.children].map((node) => {
          const cls = node.className?.toString().slice(0, 60) ?? node.tagName;
          const open = node instanceof HTMLDetailsElement ? ` open=${node.open}` : "";
          const rows = node.querySelectorAll(".chat-tool-row, .chat-activity, .chat-thinking").length;
          return `<${node.tagName.toLowerCase()} class="${cls}"${open} rows=${rows}>`;
        });
        await adDebug(`bootDOM children=${logEl.children.length}:\n${shapes.join("\n")}`);
      } catch (error) {
        console.error("[ad-debug] boot dump failed", error);
      }
    }, 8000);
  }
}
