import { useEffect, useRef, useState } from 'react';
import { formatClock } from '../monitor/tiles';

/** Time left until `atMs` as m:ss, never negative. */
export function remaining(nowMs: number, atMs: number): string {
  return formatClock(atMs - nowMs);
}

/** Estimated server time in ms, re-rendering 4 times a second; follows `serverNowMs` when it changes. */
export function useClock(serverNowMs: number): number {
  const [now, setNow] = useState(serverNowMs);
  const offset = useRef(0);
  useEffect(() => {
    offset.current = serverNowMs - Date.now();
  }, [serverNowMs]);
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now() + offset.current), 250);
    return () => clearInterval(timer);
  }, []);
  return now;
}
