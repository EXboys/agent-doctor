import type { IslandFeedRow } from "./state";

export function makeProjectPill(project: string | undefined): HTMLSpanElement | null {
  const text = project?.trim();
  if (!text) return null;
  const pill = document.createElement("span");
  pill.className = "island-project";
  pill.textContent = text;
  pill.title = text;
  return pill;
}

/** The latest thing you said and the latest reply, projected from TaskRunRegistry. */
export function latestExchange(row: IslandFeedRow): { you: string; reply: string } {
  return {
    you: row.sent.trim(),
    reply: row.spoken.trim(),
  };
}

export function conversationTurns(
  row: IslandFeedRow,
): { role: "user" | "assistant"; content: string }[] {
  if (row.turns && row.turns.length > 0) return row.turns;
  const out: { role: "user" | "assistant"; content: string }[] = [];
  if (row.sent.trim()) out.push({ role: "user", content: row.sent.trim() });
  if (row.spoken.trim()) out.push({ role: "assistant", content: row.spoken.trim() });
  return out;
}
