import { promptRequestsBrowserMcp, type MentionRef } from "../ask-resources";

export type HandsBlock = "browser" | "computer" | "both";

function mentionsBrowser(mentions: MentionRef[]): boolean {
  return mentions.some((item) => item.kind === "mcp" && item.id.toLowerCase().includes("browser"));
}

/**
 * Which closed switch this sentence needs.
 * Computer use is no longer guessed from keywords: the switch is the only gate,
 * and the model decides whether the tools are needed.
 * `browserOn` / `computerOn` are the settings switches.
 */
export function handsBlockForText(
  text: string,
  browserOn: boolean,
  _computerOn: boolean,
  mentions: MentionRef[] = [],
): HandsBlock | null {
  const browser = !browserOn && (promptRequestsBrowserMcp(text) || mentionsBrowser(mentions));
  if (browser) return "browser";
  return null;
}
