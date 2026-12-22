import type { PlayerView } from '../api/types';

export type ScreenName = 'lobby' | 'reveal' | 'killed' | 'ghost' | 'crew' | 'saboteur' | 'meeting' | 'ended';

/** The screen a phone shows; the view alone decides it, so a phone that slept comes back to the right one. */
export function screenFor({ me, phase }: PlayerView): ScreenName {
  if (phase.phase === 'meeting' || phase.phase === 'ended') return phase.phase;
  if (me.death?.cause === 'killed' && !me.death.seen) return 'killed';
  if (phase.phase !== 'playing') return phase.phase;
  if (!me.alive) return 'ghost';
  return me.role === 'saboteur' ? 'saboteur' : 'crew';
}
