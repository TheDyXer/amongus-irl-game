import type { Soon } from './views/ComingSoon';

type Route = { kind: 'device' } | { kind: 'gm' } | { kind: 'soon'; what: Soon };

/** What a path shows (docs/CONTRACT.md §8). */
export function route(pathname: string): Route {
  const path = pathname.replace(/\/+$/, '') || '/';
  if (path === '/') return { kind: 'device' };
  if (path === '/gm' || path.startsWith('/gm/')) return { kind: 'gm' };
  if (path === '/join' || path === '/play' || path.startsWith('/play/')) return { kind: 'soon', what: 'player' };
  if (path.startsWith('/b/')) return { kind: 'soon', what: 'badge' };
  if (path.startsWith('/t/')) return { kind: 'soon', what: 'task' };
  return { kind: 'soon', what: 'missing' };
}
