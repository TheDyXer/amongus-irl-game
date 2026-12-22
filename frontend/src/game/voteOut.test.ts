import assert from 'node:assert/strict';
import { it } from 'node:test';
import type { VoteOut } from '../api/types';
import en from '../i18n/en/game.json';
import hu from '../i18n/hu/game.json';
import { setLang, t } from '../i18n';
import { voteOutKey } from './voteOut';

const voted_out = { id: 'p1', name: 'PLAYER 1', color: 'red' } as const;
const cases: [VoteOut, string, string | null][] = [
  [{ voted_out, role: 'saboteur', saboteurs_left: 1, tie: false }, 'PLAYER 1 was a Saboteur.', '1 Saboteur is still on board.'],
  [{ voted_out, role: 'crew', saboteurs_left: 2, tie: false }, 'PLAYER 1 was Crew.', '2 Saboteurs are still on board.'],
  [{ voted_out, role: null, saboteurs_left: null, tie: false }, 'PLAYER 1 was voted out.', null],
  [{ voted_out: null, role: null, saboteurs_left: 2, tie: false }, 'Nobody was voted out. (Skipped)', '2 Saboteurs are still on board.'],
  [{ voted_out: null, role: null, saboteurs_left: null, tie: true }, 'Nobody was voted out. (Tie)', null],
];

for (const [result, line1, line2] of cases) {
  it(`says "${line1}"`, () => {
    setLang('en');
    const { key, params } = voteOutKey(result);
    assert.equal(t(key, params), line1);
    assert.equal('count' in params ? t('game.saboteurs_left', params) : null, line2);
    for (const texts of [en, hu]) assert.ok(key.slice('game.'.length) in texts, key);
  });
}
