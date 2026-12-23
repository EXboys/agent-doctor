const NARROW_PX = 520;

function paint(main: HTMLElement): void {
  main.classList.toggle("is-narrow", main.clientWidth > 0 && main.clientWidth < NARROW_PX);
}

/** Chat column can get tight when the folder pane is open, even if the window is wide. */
export function bindNarrowChat(): void {
  const main = document.querySelector<HTMLElement>("#chat-main");
  if (!main || main.dataset.narrowBound === "1") return;
  main.dataset.narrowBound = "1";
  paint(main);
  if (typeof ResizeObserver === "function") {
    new ResizeObserver(() => paint(main)).observe(main);
    return;
  }
  window.addEventListener("resize", () => paint(main));
}
