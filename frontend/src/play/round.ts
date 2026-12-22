import type { PlayerView, SaboteurInfo } from '../api/types';
import { remaining } from './time';

/** The reveal lasts 8 s: 2.5 s of HUSH!, then the role until the round starts. */
const ROLE_MS = 5500;

export function revealStage(nowMs: number, endsAt: number): 'hush' | 'role' {
  return endsAt - nowMs > ROLE_MS ? 'hush' : 'role';
}

export type TileState = { state: 'ready' } | { state: 'cooling'; left: string };

function cooldown(nowMs: number, readyAt: number): TileState {
  return nowMs >= readyAt ? { state: 'ready' } : { state: 'cooling', left: remaining(nowMs, readyAt) };
}

/** Null when this player cannot kill at all: a crew member or a dead saboteur. */
export function killTile(info: SaboteurInfo | null, nowMs: number): TileState | null {
  return info === null || info.kill_ready_at === null ? null : cooldown(nowMs, info.kill_ready_at);
}

export function sabotageTile(info: SaboteurInfo, commsDown: boolean, nowMs: number): TileState | { state: 'running' } {
  return commsDown ? { state: 'running' } : cooldown(nowMs, info.sabotage_ready_at);
}

/** Which "comms sabotaged" text the player reads; null while comms work. */
export function commsVariant({ me, phase }: PlayerView): 'crew' | 'saboteur' | 'ghost' | null {
  if (phase.phase !== 'playing' || !phase.comms_down) return null;
  if (!me.alive) return 'ghost';
  return me.role === 'saboteur' ? 'saboteur' : 'crew';
}

/** A body stays where it is until it is reported. `me.body` alone is not enough: it outlives the round. */
export function staysDown({ me, phase }: PlayerView): boolean {
  return me.body && phase.phase === 'playing';
}
