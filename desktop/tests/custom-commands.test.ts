import assert from "node:assert/strict";
import { parseHTML } from "linkedom";

const { document, window, Event } = parseHTML("<!doctype html><html><body></body></html>");
(globalThis as { document: Document }).document = document;
(globalThis as { window: Window }).window = window;
(globalThis as { Event: typeof Event }).Event = Event;

const {
  commandsForSlot,
  commandPromptText,
  fillComposerWithCommand,
  matchSlashCommands,
  normalizeCustomCommands,
  renderSlotButtons,
  skillMentionForCommand,
} = await import("../src/chat/custom-commands.ts");

const commands = normalizeCustomCommands([
  { id: "zeta", title: "Zeta", slots: ["slash"], order: 100, body: "z" },
  { id: "daily", title: "每日复盘", description: "总结今天", icon: "📝", slots: ["slash", "composer"], order: 5, body: "请复盘今天。", skill: "review" },
  { id: "side", title: "Side", slots: ["sidebar"], order: 100, body: "" },
  { id: "plain", slots: [], order: 100, body: "plain body" },
  { nope: true },
]);

// Normalization sorts by (order, id) and defaults missing slots to slash.
assert.deepEqual(commands.map((c) => c.id), ["daily", "plain", "side", "zeta"]);
assert.deepEqual(commands.find((c) => c.id === "plain")!.slots, ["slash"]);
assert.equal(commands.find((c) => c.id === "plain")!.title, "plain");

// Slot selection.
assert.deepEqual(commandsForSlot(commands, "composer").map((c) => c.id), ["daily"]);
assert.deepEqual(commandsForSlot(commands, "sidebar").map((c) => c.id), ["side"]);
assert.deepEqual(commandsForSlot(commands, "slash").map((c) => c.id), ["daily", "plain", "zeta"]);

// Slash matching by id, title, description; sidebar-only commands never show in "/".
assert.deepEqual(matchSlashCommands(commands, "").map((c) => c.id), ["daily", "plain", "zeta"]);
assert.deepEqual(matchSlashCommands(commands, "DAI").map((c) => c.id), ["daily"]);
assert.deepEqual(matchSlashCommands(commands, "复盘").map((c) => c.id), ["daily"]);
assert.deepEqual(matchSlashCommands(commands, "总结").map((c) => c.id), ["daily"]);
assert.deepEqual(matchSlashCommands(commands, "side").map((c) => c.id), []);
assert.equal(commandPromptText(commands.find((c) => c.id === "side")!), "Side");

// Slot rendering: buttons appear, empty slot hides its container.
const host = document.createElement("div");
document.body.appendChild(host);
let picked = "";
assert.equal(renderSlotButtons(host as unknown as HTMLElement, commands, "composer", (c) => { picked = c.id; }), 1);
assert.equal(host.hidden, false);
const buttons = host.querySelectorAll("button");
assert.equal(buttons.length, 1);
assert.equal(buttons[0]!.textContent, "📝每日复盘");
(buttons[0] as unknown as HTMLElement).dispatchEvent(new window.Event("click"));
assert.equal(picked, "daily");
assert.equal(renderSlotButtons(host as unknown as HTMLElement, commandsForSlot(commands, "slash"), "sidebar", () => {}), 0);
assert.equal(host.hidden, true, "no sidebar commands keeps the sidebar uncluttered");
assert.equal(host.querySelectorAll("button").length, 0);

// Filling the composer keeps drafts, focuses, and never submits.
const prompt = document.createElement("textarea") as unknown as HTMLTextAreaElement;
document.body.appendChild(prompt as unknown as HTMLElement);
let inputs = 0;
(prompt as unknown as HTMLElement).addEventListener("input", () => { inputs += 1; });
const daily = commands.find((c) => c.id === "daily")!;
fillComposerWithCommand(prompt, daily);
assert.equal(prompt.value, "请复盘今天。");
assert.equal(inputs, 1);
prompt.value = "草稿";
fillComposerWithCommand(prompt, daily);
assert.equal(prompt.value, "草稿 请复盘今天。");

// Slash pick replaces the "/query" token only.
prompt.value = "前面 /dai 后面";
fillComposerWithCommand(prompt, daily, { start: 3, end: 7 });
assert.equal(prompt.value, "前面 请复盘今天。 后面");

// Skill attachment mirrors a skill pick.
const candidates = [{ kind: "skill" as const, id: "review-skill", label: "Review" }];
assert.deepEqual(skillMentionForCommand(daily, candidates), { kind: "skill", id: "review-skill", label: "Review" });
assert.equal(skillMentionForCommand({ ...daily, skill: null }, candidates), null);
assert.equal(skillMentionForCommand({ ...daily, skill: "REVIEW-SKILL" }, candidates)!.id, "review-skill");

console.log("custom-commands tests passed");
