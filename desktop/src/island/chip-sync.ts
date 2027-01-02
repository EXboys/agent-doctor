/** The Windows chip is 28px tall and the card is at least 120px. */
export function chipViewMismatch(expanded: boolean, viewportHeight: number): boolean {
  if (viewportHeight <= 0) return false;
  return expanded ? viewportHeight < 80 : viewportHeight >= 80;
}

/**
 * Re-read the view while the drawn state disagrees with the window size, so a
 * missed or late `island-view` cannot leave the page stale. Costs nothing
 * while the two agree.
 */
export function watchChipViewMismatch(root: HTMLElement | null, resync: () => void): void {
  if (!root || !document.documentElement.classList.contains("is-status-chip")) return;
  window.setInterval(() => {
    if (chipViewMismatch(root.classList.contains("is-expanded"), window.innerHeight)) resync();
  }, 1000);
}
