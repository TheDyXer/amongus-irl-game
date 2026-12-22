import type { Color } from '../api/types';
import { COLOR_NAMES } from '../theme/colors';

/** The colours of the join form after `err.color_taken`: those that are gone, and a free one in place of the refused. */
export function afterColorTaken(free: readonly Color[], rand: () => number = Math.random): { taken: Color[]; color: Color | null } {
  return { taken: COLOR_NAMES.filter((c) => !free.includes(c)), color: free[Math.floor(rand() * free.length)] ?? null };
}
