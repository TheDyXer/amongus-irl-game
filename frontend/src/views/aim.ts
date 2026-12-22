/** The dish of the Comms station. All angles are degrees from straight up, right is positive. */

const ARC = 70;
const LIMIT = 74;
const STEP = 12;
const TOLERANCE = 6;

/** The satellite's place on the arc, −70 to 70. The server draws the seed evenly from 32 bits. */
export function target(seed: number): number {
  return (seed % (2 * ARC + 1)) - ARC;
}

export function aligned(angle: number, at: number): boolean {
  return Math.abs(angle - at) <= TOLERANCE;
}

/** The dish starts on the other side, so nobody finds it already aimed. */
export function startAngle(at: number): number {
  return at > 0 ? -50 : 50;
}

/** One press. The step is twice the tolerance, so no satellite lies between two steps. */
export function turn(angle: number, way: -1 | 1): number {
  return Math.max(-LIMIT, Math.min(LIMIT, angle + way * STEP));
}
