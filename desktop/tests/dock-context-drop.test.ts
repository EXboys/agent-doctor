import { describe, it } from "node:test";
import assert from "node:assert/strict";
import {
  hitTestDockAgent,
  normalizeDroppedPaths,
  pickDropTargetRuntime,
  resolveDropClientPoint,
} from "../src/dock/file-drop";
import {
  formatScreenshotHint,
  formatWindowContextDraft,
  mergePrefillText,
} from "../src/chat/dock-prefill";

describe("dock context prefill formatting", () => {
  it("formats app name, window title, and multiline selected text", () => {
    const zhDraft = formatWindowContextDraft(
      {
        appName: "Cursor",
        windowTitle: "dock.rs",
        selectedText: "fn main() {\n  println!(\"hi\");\n}",
      },
      true,
    );
    assert.equal(
      zhDraft,
      '[当前窗口] Cursor — dock.rs\n> fn main() {\n>   println!("hi");\n> }\n\n',
    );

    const enDraft = formatWindowContextDraft(
      { appName: "Safari", windowTitle: null, selectedText: null },
      false,
    );
    assert.equal(enDraft, "[Current window] Safari\n\n");
    assert.equal(
      formatWindowContextDraft({ appName: null, windowTitle: null, selectedText: "   " }, true),
      "",
    );
  });

  it("merges prefill non-destructively without wiping typed user text", () => {
    const draft = "[当前窗口] Cursor — dock.rs\n\n";
    assert.equal(mergePrefillText("", draft), draft);
    assert.equal(
      mergePrefillText("帮我看看这个报错", draft),
      "帮我看看这个报错\n\n[当前窗口] Cursor — dock.rs\n\n",
    );
    // Idempotent if the same draft is already present
    assert.equal(
      mergePrefillText("帮我看看\n\n[当前窗口] Cursor — dock.rs\n\n", draft),
      "帮我看看\n\n[当前窗口] Cursor — dock.rs\n\n",
    );
  });

  it("formats non-fatal screenshot hints in zh and en", () => {
    assert.match(
      formatScreenshotHint("missing_screen_recording_permission", true) ?? "",
      /屏幕录制/,
    );
    assert.match(
      formatScreenshotHint("missing_screen_recording_permission", false) ?? "",
      /Screen Recording/,
    );
    assert.equal(formatScreenshotHint(null, true), null);
  });
});

describe("dock file drop coordinate and target resolution", () => {
  it("keeps macOS logical points and scales Windows physical pixels", () => {
    // macOS WKWebView: wry sends logical points even on Retina (dpr=2)
    assert.deepEqual(
      resolveDropClientPoint({ x: 36, y: 200 }, 2, { width: 72, height: 340 }, true),
      { x: 36, y: 200 },
    );
    // Windows WebView2: ScreenToClient sends physical pixels (dpr=2)
    assert.deepEqual(
      resolveDropClientPoint({ x: 72, y: 200 }, 2, { width: 72, height: 340 }, false),
      { x: 36, y: 100 },
    );
    // Fallback when physical coords exceed viewport on macOS
    assert.deepEqual(
      resolveDropClientPoint({ x: 72, y: 500 }, 2, { width: 72, height: 340 }, true),
      { x: 36, y: 250 },
    );
    assert.deepEqual(
      resolveDropClientPoint({ x: 36, y: 100 }, 1, { width: 72, height: 340 }, false),
      { x: 36, y: 100 },
    );
  });

  it("hit-tests agent icons with small gap tolerance", () => {
    const rects = [
      { runtime: "claude-code", left: 15, top: 48, right: 57, bottom: 90 },
      { runtime: "codex", left: 15, top: 98, right: 57, bottom: 140 },
    ];
    assert.equal(hitTestDockAgent({ x: 36, y: 70 }, rects), "claude-code");
    assert.equal(hitTestDockAgent({ x: 36, y: 92 }, rects), "claude-code");
    assert.equal(hitTestDockAgent({ x: 36, y: 96 }, rects), "codex");
    assert.equal(hitTestDockAgent({ x: 36, y: 200 }, rects), null);
  });

  it("picks hovered agent first, then active runtime, then first available", () => {
    assert.equal(
      pickDropTargetRuntime("codex", "claude-code", ["claude-code", "codex"]),
      "codex",
    );
    assert.equal(
      pickDropTargetRuntime(null, "claude-code", ["hermes", "claude-code"]),
      "claude-code",
    );
    assert.equal(pickDropTargetRuntime(null, null, ["hermes", "codex"]), "hermes");
    assert.equal(pickDropTargetRuntime(null, null, []), null);
  });

  it("normalizes and deduplicates dropped file paths", () => {
    assert.deepEqual(
      normalizeDroppedPaths(["", "  /tmp/a.png  ", "/tmp/a.png", "/tmp/b.md"]),
      ["/tmp/a.png", "/tmp/b.md"],
    );
  });
});
