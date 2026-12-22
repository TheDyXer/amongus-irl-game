import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { it } from 'node:test';
import { COLOR_NAMES, COLORS } from './colors';

it('has the 15 player colours of docs/DECISIONS.md', () => {
  const text = readFileSync(new URL('../../../docs/DECISIONS.md', import.meta.url), 'utf8').split('Player colours')[1].split('\n\n')[0];
  const listed = [...text.matchAll(/([a-z]+)\s+`(#\w{6})`\s+`(#\w{6})`/g)].map(([, name, body, shadow]) => [name, { body, shadow }]);
  assert.equal(COLOR_NAMES.length, 15);
  assert.deepEqual(COLORS, Object.fromEntries(listed));
});
