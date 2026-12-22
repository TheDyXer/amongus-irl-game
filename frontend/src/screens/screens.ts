import type { EndedOverlay, MeetingCalledOverlay, PublicPlayer, ScreenBody } from '../api/types';
import type { Params } from '../i18n/translate';

export type Scene =
  | 'none'
  | 'lobby'
  | 'hush'
  | 'meeting_called'
  | 'body_found'
  | 'vote_out'
  | 'crew_wins'
  | 'saboteurs_win';

/** What a shared screen shows over its cameras; the server decides it. */
export function sceneOf(body: ScreenBody): Scene {
  const overlay = 'game' in body ? body.game.overlay : null;
  if (!overlay) return 'none';
  switch (overlay.kind) {
    case 'lobby':
      return 'lobby';
    case 'hush':
      return 'hush';
    case 'meeting_called':
      return overlay.reason === 'body' ? 'body_found' : 'meeting_called';
    case 'vote_out':
      return 'vote_out';
    case 'ended':
      return overlay.winner === 'crew' ? 'crew_wins' : 'saboteurs_win';
  }
}

/** The names behind the two robots of the meeting band; null when a player has left the game. */
export function calledLine({ reason, caller, body }: MeetingCalledOverlay): { key: string; params: Params } | null {
  if (reason === 'gm') return { key: 'tv.called_by_gm', params: {} };
  if (!caller) return null;
  if (reason === 'button') return { key: 'tv.called_by', params: { name: caller.name } };
  return body && { key: 'tv.found_by', params: { name: caller.name, body: body.name } };
}

export function saboteurs({ roles }: EndedOverlay): PublicPlayer[] {
  return roles.filter(({ role }) => role === 'saboteur').map(({ player }) => player);
}

export function winners(ended: EndedOverlay): PublicPlayer[] {
  if (ended.winner === 'saboteurs') return saboteurs(ended);
  return ended.roles.filter(({ role }) => role === 'crew').map(({ player }) => player);
}

const WIDTHS = [190, 150, 120, 100];

/** Size and height above the front row of winner `i` of `n`, in mock-up pixels; 8 to 14 stand in two rows of one size. */
export function podium(i: number, n: number): { width: number; lift: number } {
  if (n > 7) return { width: 100, lift: 0 };
  const rank = Math.floor(Math.abs(i - (n - 1) / 2));
  return { width: WIDTHS[rank], lift: rank * 40 };
}

/** The join address as a person types it: no scheme, no code. */
export function joinAddress(url: string): string {
  return url.replace(/^\w+:\/\//, '').split('?')[0];
}
