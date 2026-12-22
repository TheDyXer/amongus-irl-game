import assert from 'node:assert/strict';
import { it } from 'node:test';
import { remaining } from './time';

it('shows minutes and two-digit seconds, never negative', () => {
  assert.equal(remaining(1000, 24_000), '0:23');
  assert.equal(remaining(0, 65_000), '1:05');
  assert.equal(remaining(5000, 1000), '0:00');
});
