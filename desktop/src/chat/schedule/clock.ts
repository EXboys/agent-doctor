/**
 * Client-to-server clock offset helpers for schedules.
 *
 * `offsetMs = serverNowMs - localNowMs` (measured from TeamUps HTTP `Date` headers).
 * Below 1 minute we leave wall-clock times untouched so normal network jitter never
 * shifts a scheduled minute.
 */

export const CLOCK_SKEW_THRESHOLD_MS = 60_000;

/**
 * Translate a user-picked `once` wall-clock HH:MM (in local clock terms) into the
 * equivalent server wall-clock HH:MM so "5 minutes from now" fires 5 minutes from now
 * even when the local machine clock drifts from the server.
 */
export function alignOnceHhmmToServer(
  localHhmm: string,
  localNowMs: number,
  offsetMs: number,
): string {
  if (!Number.isFinite(offsetMs) || Math.abs(offsetMs) < CLOCK_SKEW_THRESHOLD_MS) {
    return localHhmm;
  }
  const match = /^(\d{1,2}):(\d{2})$/.exec(localHhmm.trim());
  if (!match) return localHhmm;
  const h = Number(match[1]);
  const m = Number(match[2]);
  if (h > 23 || m > 59) return localHhmm;

  const now = new Date(localNowMs);
  const target = new Date(
    now.getFullYear(),
    now.getMonth(),
    now.getDate(),
    h,
    m,
    0,
    0,
  );
  if (target.getTime() <= localNowMs) {
    target.setDate(target.getDate() + 1);
  }
  const roundedServerMs = Math.round((target.getTime() + offsetMs) / 60_000) * 60_000;
  const aligned = new Date(roundedServerMs);
  const hh = String(aligned.getHours()).padStart(2, "0");
  const mm = String(aligned.getMinutes()).padStart(2, "0");
  return `${hh}:${mm}`;
}

/**
 * Convert a server-originated timestamp into the user's perceived local clock when
 * significant clock skew is detected.
 */
export function displayTimeFromServerMs(serverAtMs: number, offsetMs: number): number {
  if (!serverAtMs || !Number.isFinite(offsetMs) || Math.abs(offsetMs) < CLOCK_SKEW_THRESHOLD_MS) {
    return serverAtMs;
  }
  return serverAtMs - offsetMs;
}

/**
 * Format a short relative countdown (e.g. "5 分钟后" / "in 5m") when a scheduled run
 * is within the next 60 minutes, immune to local clock skew.
 */
export function formatRelativeCountdown(
  serverAtMs: number,
  localNowMs: number,
  offsetMs: number,
  zh: boolean,
): string | null {
  if (!serverAtMs) return null;
  const effectiveNow = localNowMs + (Number.isFinite(offsetMs) ? offsetMs : 0);
  const remainingMs = serverAtMs - effectiveNow;
  if (remainingMs <= 0 || remainingMs >= 60 * 60_000) return null;
  const mins = Math.max(1, Math.round(remainingMs / 60_000));
  return zh ? `${mins} 分钟后` : `in ${mins}m`;
}
