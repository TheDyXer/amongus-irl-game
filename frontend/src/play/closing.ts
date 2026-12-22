import type { Ended } from '../api/state';

/** stay: the client reconnects by itself; check: ask /api/player/me, and go to the join page without a session. */
export type Closing = 'stay' | 'check' | 'join' | 'elsewhere';

/** What the phone does about its socket. `unopened`: sockets in a row that closed before they opened (a browser hides the 401). */
export function closing(ended: Ended | null, unopened: number): Closing {
  if (ended === 'auth') return 'join';
  if (ended === 'replaced') return 'elsewhere';
  return unopened > 0 ? 'check' : 'stay';
}

/** The `ref` of the player's own LEAVE, while the server may still accept it. */
export const ownLeave: { ref: string | null } = { ref: null };

/** How the phone's player went: by the player's own LEAVE, or by a kick or a move to another phone. */
export type Gone = 'left' | 'lost';

/** The text at the top of the join page, or null. `gone` is null when this page had no player. */
export function joinNotice(badLink: string | null, gone: Gone | null): string | null {
  return badLink ?? (gone === 'lost' ? 'play.lost_player' : null);
}
