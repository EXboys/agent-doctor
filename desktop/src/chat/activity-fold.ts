/**
 * Live tool groups fold into a summary bar once they grow long. The reader's
 * own choice wins over that automatic rule, in both directions, and the
 * automatic rule uses two thresholds so a group hovering near one count does
 * not flap open and closed as rows fold or page in and out.
 */

export type UserFold = "expanded" | "collapsed";

/** Auto-fold a live group once it has more visible rows than this. */
export const LIVE_GROUP_COLLAPSE_ABOVE = 8;
/** Auto-unfold a folded live group only once it has fewer visible rows than this. */
export const LIVE_GROUP_EXPAND_BELOW = 5;

const userFolds = new WeakMap<HTMLDetailsElement, UserFold>();

export function rememberUserFold(group: HTMLDetailsElement, fold: UserFold): void {
  userFolds.set(group, fold);
}

export function userFoldOf(group: HTMLDetailsElement): UserFold | undefined {
  return userFolds.get(group);
}

export function decideLiveGroup(opts: {
  rows: number;
  open: boolean;
  user?: UserFold;
}): { open: boolean; showSummary: boolean } {
  if (opts.user === "collapsed") return { open: false, showSummary: true };
  if (opts.user === "expanded") {
    return { open: true, showSummary: opts.rows >= LIVE_GROUP_EXPAND_BELOW };
  }
  let open = opts.open;
  if (opts.rows > LIVE_GROUP_COLLAPSE_ABOVE) open = false;
  else if (opts.rows < LIVE_GROUP_EXPAND_BELOW) open = true;
  // A folded group always keeps its summary bar so it can be reopened.
  return { open, showSummary: !open || opts.rows >= LIVE_GROUP_EXPAND_BELOW };
}

/**
 * Record clicks on the group's own summary as the reader's choice. The click
 * runs before the default toggle, so the state after the click is the
 * opposite of `group.open` now. Clicks on row summaries bubble up here and
 * are ignored.
 */
export function bindUserFoldMemory(group: HTMLDetailsElement): void {
  group.addEventListener("click", (event) => {
    const target = event.target as Element | null;
    const summary = target?.closest?.("summary");
    if (!summary || summary.parentElement !== group) return;
    if (!group.classList.contains("is-live")) return;
    rememberUserFold(group, group.open ? "collapsed" : "expanded");
  });
}

/** Apply the live fold rule to a group. */
export function syncLiveGroupFold(
  group: HTMLDetailsElement,
  summary: HTMLElement,
  rows: number,
  label: string,
): void {
  const next = decideLiveGroup({ rows, open: group.open, user: userFoldOf(group) });
  summary.hidden = !next.showSummary;
  if (next.showSummary) summary.textContent = label;
  if (group.open !== next.open) group.open = next.open;
}
