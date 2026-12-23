const STORAGE_KEY = "ad.ask.readComfort";

export function readComfortEnabled(): boolean {
  try {
    return localStorage.getItem(STORAGE_KEY) === "1";
  } catch {
    return false;
  }
}

export function setReadComfortEnabled(on: boolean): void {
  try {
    localStorage.setItem(STORAGE_KEY, on ? "1" : "0");
  } catch {
    /* ignore */
  }
  applyReadComfort();
}

export function applyReadComfort(): void {
  if (typeof document === "undefined") return;
  if (readComfortEnabled()) document.documentElement.dataset.read = "comfort";
  else delete document.documentElement.dataset.read;
}
