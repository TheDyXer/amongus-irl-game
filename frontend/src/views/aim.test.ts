import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { aligned, startAngle, target, turn } from './aim';

const SEEDS = [...Array(300).keys(), 2 ** 31, 2 ** 32 - 1];

describe('target', () => {
  it('is the same for the same seed and lies on the arc', () => {
    for (const seed of SEEDS) {
      const at = target(seed);
      assert.equal(at, target(seed));
      assert.ok(Number.isInteger(at) && at >= -70 && at <= 70, `${seed} → ${at}`);
    }
    assert.ok(new Set(SEEDS.map(target)).size > 100);
  });
});

describe('aligned', () => {
  it('allows 6 degrees either way', () => {
    assert.equal(aligned(8, 2), true);
    assert.equal(aligned(-4, 2), true);
    assert.equal(aligned(10, 2), false);
    assert.equal(aligned(-5, 2), false);
  });
});

describe('turn', () => {
  it('never starts on the satellite and always gets there', () => {
    for (let at = -70; at <= 70; at++) {
      let angle = startAngle(at);
      assert.equal(aligned(angle, at), false);
      const way = at > angle ? 1 : -1;
      for (let i = 0; i < 12 && !aligned(angle, at); i++) angle = turn(angle, way);
      assert.ok(aligned(angle, at), `never reaches ${at}`);
    }
  });

  it('stops at both ends', () => {
    assert.equal(turn(70, 1), 74);
    assert.equal(turn(-74, -1), -74);
  });
});
