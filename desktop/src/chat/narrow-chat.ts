const NARROW_PX = 520;

function paint(main: HTMLElement): void {
  if (main.dataset.filesSlide || main.parentElement?.dataset.sideSlide) return;
  const col = main.classList.contains("is-files-split")
    ? main.querySelector<HTMLElement>(".chat-composer") ?? main
    : main;
  main.classList.toggle("is-narrow", col.clientWidth > 0 && col.clientWidth < NARROW_PX);
}

/** Chat column can get tight when the folder pane is open, even if the window is wide. */
export function bindNarrowChat(): void {
  const main = document.querySelector<HTMLElement>("#chat-main");
  if (!main || main.dataset.narrowBound === "1") return;
  main.dataset.narrowBound = "1";
  paint(main);
  document.addEventListener("ad-panel-slide-end", () => paint(main));
  if (typeof ResizeObserver === "function") {
    new ResizeObserver(() => paint(main)).observe(main);
    return;
  }
  window.addEventListener("resize", () => paint(main));
}
