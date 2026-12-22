import assert from 'node:assert/strict';
import { it } from 'node:test';
import type { Color } from '../api/types';
import { COLOR_NAMES } from '../theme/colors';
import { afterColorTaken } from './colorTaken';

it('marks every colour that is gone and picks a free one', () => {
  const free: Color[] = ['lime', 'white', 'black'];
  const { taken, color } = afterColorTaken(free, () => 0.5);
  assert.deepEqual([...taken, ...free].sort(), [...COLOR_NAMES].sort());
  assert.equal(color, 'white');
  assert.equal(afterColorTaken(free, () => 0).color, 'lime');
  assert.equal(afterColorTaken(free, () => 0.999).color, 'black');
});

it('picks nothing when no colour is free', () => {
  assert.deepEqual(afterColorTaken([]), { taken: COLOR_NAMES, color: null });
});
