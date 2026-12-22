import { useEffect } from 'react';

/** Keeps the screen on while the page is visible; where that is not possible nothing happens. */
export function useWakeLock(): void {
  useEffect(() => {
    if (!('wakeLock' in navigator)) return; // plain http, or an old browser
    let mounted = true;
    let lock: WakeLockSentinel | undefined;
    const ask = () => {
      // The browser lets go of the lock whenever the page is hidden.
      if (document.visibilityState !== 'visible') return;
      navigator.wakeLock.request('screen').then(
        (got) => {
          if (mounted) lock = got;
          else void got.release();
        },
        () => undefined,
      );
    };
    ask();
    document.addEventListener('visibilitychange', ask);
    return () => {
      mounted = false;
      document.removeEventListener('visibilitychange', ask);
      void lock?.release();
    };
  }, []);
}
