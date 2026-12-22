import { request } from './http';
import type { JoinBody, PlayerMe, PushKey, RelinkBody } from './types';

/** Whether this browser holds the session of a player (docs/CONTRACT-PHASE2.md §2). */
export async function playerMe(): Promise<PlayerMe> {
  return request('GET', '/api/player/me');
}

export async function join(body: JoinBody): Promise<void> {
  await request('POST', '/api/join', body);
}

/** Moves the player with this short code, or of this move ticket, to this browser. */
export async function relink(by: { short_code: string } | { ticket: string }): Promise<void> {
  await request('POST', '/api/player/relink', by satisfies RelinkBody);
}

/** Whether this server sends push messages: it answers 404 when they are off. */
export async function pushOffered(): Promise<boolean> {
  return request<PushKey>('GET', '/api/push/key').then(
    () => true,
    () => false,
  );
}
