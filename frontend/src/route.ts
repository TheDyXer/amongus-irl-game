type Route = { kind: 'device' } | { kind: 'gm' } | { kind: 'player' } | { kind: 'soon'; what: 'missing' };

/** What a path shows (docs/CONTRACT.md §8). */
export function route(pathname: string): Route {
  const path = pathname.replace(/\/+$/, '') || '/';
  if (path === '/') return { kind: 'device' };
  if (path === '/gm' || path.startsWith('/gm/')) return { kind: 'gm' };
  if (path === '/join' || path === '/play' || path.startsWith('/play/')) return { kind: 'player' };
  if (path.startsWith('/b/') || path.startsWith('/t/')) return { kind: 'player' };
  return { kind: 'soon', what: 'missing' };
}
