import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type { Overlay, PublicPlayer, ScreenBody } from '../api/types';
import { WIN_REASON } from '../game/winReason';
import { setLang, t } from '../i18n';
import { calledLine, joinAddress, podium, saboteurs, sceneOf, winners } from './screens';

const MAX: PublicPlayer = { id: '1', name: 'MAX', color: 'red' };
const ZOE: PublicPlayer = { id: '2', name: 'ZOE', color: 'teal' };
const monitor = { mode: 'cams' as const, tiles: [], ends_at: null };
const wall = (overlay: Overlay | null): ScreenBody => ({ view: 'spectator', monitor, watching: false, game: { phase: 'playing', overlay } });
const called = (reason: 'button' | 'body' | 'gm', caller: PublicPlayer | null, body: PublicPlayer | null) =>
  ({ kind: 'meeting_called', reason, caller, body, until: 1 }) as const;
const roles = [{ player: MAX, role: 'crew' as const }, { player: ZOE, role: 'saboteur' as const }];

describe('sceneOf', () => {
  it('names the scene of every overlay', () => {
    const result = { voted_out: null, role: null, saboteurs_left: null, tie: true };
    const cases: [Overlay | null, string][] = [
      [null, 'none'],
      [{ kind: 'lobby', join_url: '', join_code: 'K7QP', players: [], max_players: 15, saboteurs: 1 }, 'lobby'],
      [{ kind: 'hush', until: 1 }, 'hush'],
      [called('button', MAX, null), 'meeting_called'],
      [called('gm', null, null), 'meeting_called'],
      [called('body', MAX, ZOE), 'body_found'],
      [{ kind: 'vote_out', result, until: 1 }, 'vote_out'],
      [{ kind: 'ended', winner: 'crew', reason: 'votes', roles }, 'crew_wins'],
      [{ kind: 'ended', winner: 'saboteurs', reason: 'kills', roles }, 'saboteurs_win'],
    ];
    for (const [overlay, scene] of cases) assert.equal(sceneOf(wall(overlay)), scene);
  });

  it('has nothing for the stations', () => {
    assert.equal(sceneOf({ view: 'comms', sabotaged: true, seed: 1 }), 'none');
    assert.equal(sceneOf({ view: 'emergency', state: 'idle', cooldown_until: null, callers: [] }), 'none');
  });
});

describe('calledLine', () => {
  it('says who called, in words', () => {
    assert.deepEqual(calledLine(called('button', MAX, null)), { key: 'tv.called_by', params: { name: 'MAX' } });
    assert.deepEqual(calledLine(called('gm', null, null)), { key: 'tv.called_by_gm', params: {} });
    assert.deepEqual(calledLine(called('body', MAX, ZOE)), { key: 'tv.found_by', params: { name: 'MAX', body: 'ZOE' } });
  });

  it('is silent when the player is gone', () => {
    assert.equal(calledLine(called('button', null, null)), null);
    assert.equal(calledLine(called('body', MAX, null)), null);
  });
});

describe('the end', () => {
  it('puts the winning side on the stage and names the saboteurs', () => {
    assert.deepEqual(winners({ winner: 'crew', reason: 'votes', roles }), [MAX]);
    assert.deepEqual(winners({ winner: 'saboteurs', reason: 'kills', roles }), [ZOE]);
    assert.deepEqual(saboteurs({ winner: 'crew', reason: 'votes', roles }), [ZOE]);
  });

  it('has the sizes of the mock-up, the middle in front', () => {
    const widths = (n: number) => Array.from({ length: n }, (_, i) => podium(i, n).width);
    assert.deepEqual(widths(5), [120, 150, 190, 150, 120]);
    assert.deepEqual(widths(2), [190, 190]);
    assert.deepEqual(widths(14), Array(14).fill(100));
  });

  it('fits up to 7 winners in one row of the 1280 stage', () => {
    for (let n = 1; n <= 7; n++) {
      const row = Array.from({ length: n }, (_, i) => Math.max(130, podium(i, n).width) + 12);
      assert.ok(row.reduce((a, b) => a + b) <= 1240, `${n}`);
    }
  });
});

describe('joinAddress', () => {
  it('leaves only what a person types', () => {
    assert.equal(joinAddress('https://play.example.org/join?c=K7QP'), 'play.example.org/join');
    assert.equal(joinAddress('http://192.0.2.5:8740/join?c=K7QP'), '192.0.2.5:8740/join');
  });
});

describe('texts with a number or a reason', () => {
  it('counts the saboteurs of the round', () => {
    assert.equal(t('tv.saboteurs_this_round', { count: 1 }), '1 saboteur this round');
    assert.equal(t('tv.saboteurs_this_round', { count: 2 }), '2 saboteurs this round');
    setLang('hu');
    assert.equal(t('tv.saboteurs_this_round', { count: 2 }), '2 szabotőr ebben a körben');
    setLang('en');
  });

  it('has a line for every reason to end', () => {
    assert.deepEqual(Object.values(WIN_REASON).map((key) => t(key)), [
      'NO SABOTEUR IS LEFT',
      'THEY MATCH THE LIVING CREW',
      'ALL TASKS DONE',
      'THE GAME MASTER ENDED THE ROUND',
    ]);
  });
});
