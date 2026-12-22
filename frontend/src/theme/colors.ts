import type { Color } from '../api/types';

/** The player colours of docs/DECISIONS.md, in the order of the join page's colour picker. */
export const COLORS: Record<Color, { body: string; shadow: string }> = {
  red: { body: '#E5484D', shadow: '#A32A35' },
  orange: { body: '#F58A1F', shadow: '#B45A0C' },
  yellow: { body: '#F2D13A', shadow: '#B8961A' },
  lime: { body: '#9BDB3A', shadow: '#5F9A1E' },
  green: { body: '#2FA36B', shadow: '#1B6E47' },
  teal: { body: '#2CC7C0', shadow: '#178A86' },
  sky: { body: '#8FD0FF', shadow: '#5A97C8' },
  blue: { body: '#3D7BF2', shadow: '#2450B0' },
  purple: { body: '#8B5CF6', shadow: '#5B34B8' },
  pink: { body: '#F06CB4', shadow: '#B03F82' },
  brown: { body: '#9A6B43', shadow: '#654227' },
  olive: { body: '#8A8F3A', shadow: '#5A5E22' },
  white: { body: '#E8ECF2', shadow: '#A9B2C0' },
  grey: { body: '#8A93A3', shadow: '#5C6575' },
  black: { body: '#4A5160', shadow: '#2B303B' },
};

export const COLOR_NAMES = Object.keys(COLORS) as Color[];
