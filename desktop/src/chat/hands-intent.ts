import type { MentionRef } from "../ask-resources";

export type HandsBlock = "browser" | "computer" | "both";

/**
 * Switches are permission. Send is never blocked by guessing the sentence.
 * The model decides whether browser or computer tools are needed.
 */
export function handsBlockForText(
  _text: string,
  _browserOn: boolean,
  _computerOn: boolean,
  _mentions: MentionRef[] = [],
): HandsBlock | null {
  return null;
}
