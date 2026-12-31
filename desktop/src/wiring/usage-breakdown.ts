const breakdownEl = document.querySelector<HTMLElement>("#usage-breakdown");
const tabsEl = document.querySelector<HTMLElement>("#usage-breakdown-tabs");

function tabs(): HTMLButtonElement[] {
  return tabsEl ? Array.from(tabsEl.querySelectorAll<HTMLButtonElement>("[data-usage-view]")) : [];
}

function select(view: string, focus = false): void {
  for (const tab of tabs()) {
    const active = tab.dataset.usageView === view;
    tab.classList.toggle("is-active", active);
    tab.setAttribute("aria-selected", String(active));
    tab.tabIndex = active ? 0 : -1;
    const list = document.querySelector<HTMLElement>(`#usage-by-${tab.dataset.usageView}`);
    if (list) {
      list.hidden = !active;
      list.classList.toggle("is-active", active);
      const block = list.closest<HTMLElement>(".usage-block");
      if (block) {
        block.hidden = !active;
        block.classList.toggle("is-active", active);
      }
    }
    if (active && focus) tab.focus();
  }
}

export function setUsageBreakdownVisible(visible: boolean): void {
  if (breakdownEl) breakdownEl.hidden = !visible;
}

export function bindUsageBreakdown(): void {
  tabsEl?.addEventListener("click", (event) => {
    const tab = (event.target as HTMLElement | null)?.closest<HTMLButtonElement>("[data-usage-view]");
    if (tab?.dataset.usageView) select(tab.dataset.usageView);
  });
  tabsEl?.addEventListener("keydown", (event) => {
    const items = tabs();
    const current = items.findIndex((tab) => tab === event.target);
    if (current < 0) return;
    let next: number;
    if (event.key === "ArrowRight") next = (current + 1) % items.length;
    else if (event.key === "ArrowLeft") next = (current - 1 + items.length) % items.length;
    else if (event.key === "Home") next = 0;
    else if (event.key === "End") next = items.length - 1;
    else return;
    event.preventDefault();
    const view = items[next]?.dataset.usageView;
    if (view) select(view, true);
  });
}
