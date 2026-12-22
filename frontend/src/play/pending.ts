const KEY = 'pending_scan';
const KEEP_MS = 60_000;

/** Keeps the token of a `/b/<token>` or `/t/<token>` link for this tab; any other path stores nothing. */
export function storePending(path: string, now: number): void {
  const token = /^\/[bt]\/([a-z2-7]{16})\/?$/.exec(path)?.[1];
  if (token) sessionStorage.setItem(KEY, `${now} ${token}`);
}

/** The kept token, once, and only within 60 s. It is a secret of the badge: never log it. */
export function takePending(now: number): string | null {
  const kept = sessionStorage.getItem(KEY);
  if (kept === null) return null;
  sessionStorage.removeItem(KEY);
  const [at, token] = kept.split(' ');
  return now - Number(at) < KEEP_MS ? token : null;
}
