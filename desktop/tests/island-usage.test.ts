/**
 * Run from desktop/: node --import tsx tests/island-usage.test.ts
 */
import assert from "node:assert/strict";
import { appendIslandUsage, islandUsageView, renderIslandUsage } from "../src/island/usage-view";
import type { TaskRun, TaskRunUsage } from "../src/types";

class FakeElement {
  className = "";
  title = "";
  textContent = "";
  style: Record<string, string> = {};
  dataset: Record<string, string> = {};
  children: FakeElement[] = [];
  setAttribute(): void {}
  append(...items: FakeElement[]): void { this.children.push(...items); }
  querySelector(): FakeElement | null { return null; }
}
let created = 0;
Object.defineProperty(globalThis, "document", {
  configurable: true,
  value: { createElement: () => { created++; return new FakeElement(); } },
});

const usage = (overrides: Partial<TaskRunUsage> = {}): TaskRunUsage => ({
  input_tokens: 0,
  output_tokens: 0,
  cache_read_tokens: 0,
  ...overrides,
});

for (const [used, level] of [
  [0, "normal"],
  [42, "normal"],
  [69.9, "normal"],
  [70, "warn"],
  [89.9, "warn"],
  [90, "danger"],
  [100, "danger"],
  [120, "danger"],
] as const) {
  const view = islandUsageView(usage({ context_used: used, context_limit: 100 }));
  assert.ok(view);
  assert.equal(view.level, level);
  assert.equal(view.context, "Ctx " + Math.min(100, Math.round(used)) + "%");
}

{
  const view = islandUsageView(usage({
    input_tokens: 220,
    cache_read_tokens: 780,
    cache_write_tokens: 100,
    context_used: 1100,
    context_limit: 2000,
  }));
  assert.equal(view?.text, "Ctx 55% · Cache 78%");
}
assert.equal(islandUsageView(usage({ cache_read_tokens: 50 }))?.cache, "Cache 100%");
assert.equal(islandUsageView(usage({ input_tokens: 1200, output_tokens: 300 }))?.text, "1.5k tokens");
assert.equal(islandUsageView(usage({ output_tokens: 12 }))?.text, "12 tokens");
assert.equal(
  islandUsageView(usage({ input_tokens: 50, context_used: 50, context_limit: 0 }))?.text,
  "50 tokens",
);
assert.equal(
  islandUsageView(usage({ input_tokens: 70, context_used: 70 }))?.text,
  "70 tokens",
);

for (const empty of [undefined, null, usage()]) {
  assert.equal(islandUsageView(empty), null);
  assert.equal(renderIslandUsage(islandUsageView(empty)), null);
}
appendIslandUsage(null as unknown as HTMLElement, undefined);
appendIslandUsage(null as unknown as HTMLElement, { id: "old" } as TaskRun);
assert.equal(created, 0);

{
  const item = new FakeElement();
  const copy = new FakeElement();
  item.querySelector = () => copy;
  const run = {
    id: "chat",
    usage: usage({ input_tokens: 20, cache_read_tokens: 70, context_used: 90, context_limit: 100 }),
  } as TaskRun;
  appendIslandUsage(item as unknown as HTMLElement, run);
  assert.equal(copy.children.length, 1);
  const line = copy.children[0];
  assert.equal(line.className, "island-usage");
  assert.deepEqual(line.children.map((child) => child.textContent), ["Ctx 90%", "·", "Cache 78%"]);
  assert.equal(line.children[0].dataset.level, "danger");
  assert.ok(line.children[0].style.color);
  assert.equal(line.children[0].style.color, "color-mix(in srgb, var(--danger) 55%, white)");
}

console.log("island-usage tests passed");
