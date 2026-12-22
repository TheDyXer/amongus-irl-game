import assert from 'node:assert/strict';
import { it } from 'node:test';
import type { Me, PlayerView, PlayingPhase, SaboteurInfo } from '../api/types';
import { commsVariant, killTile, revealStage, sabotageTile, staysDown } from './round';

const T = 100_000;
const info = (kill_ready_at: number | null, sabotage_ready_at = T): SaboteurInfo => ({ kill_ready_at, sabotage_ready_at, teammates: [] });

const me: Me = {
  id: 'p1',
  name: 'P1',
  color: 'teal',
  badge: 7,
  short_code: 'CODE1',
  role: 'crew',
  alive: true,
  death: null,
  body: false,
  meetings_left: 1,
  push: false,
};
const playing = (who: Partial<Me>, phase: Partial<PlayingPhase> = {}): PlayerView => ({
  lang: 'en',
  volume: 1,
  me: { ...me, ...who },
  phase: { phase: 'playing', comms_down: true, saboteur: null, tasks: null, task_bar: null, ...phase },
});

it('hushes for the first 2.5 of the 8 seconds, then shows the role', () => {
  assert.equal(revealStage(T, T + 8000), 'hush');
  assert.equal(revealStage(T, T + 5501), 'hush');
  assert.equal(revealStage(T, T + 5500), 'role');
  assert.equal(revealStage(T, T - 1), 'role');
});

it('shows the kill as cooling down until the server time, then as ready', () => {
  assert.deepEqual(killTile(info(T + 23_000), T), { state: 'cooling', left: '0:23' });
  assert.deepEqual(killTile(info(T + 1), T), { state: 'cooling', left: '0:01' });
  assert.deepEqual(killTile(info(T), T), { state: 'ready' });
});

it('shows no kill to a crew member or a dead saboteur', () => {
  assert.equal(killTile(null, T), null);
  assert.equal(killTile(info(null), T), null);
});

it('lets a saboteur sabotage only after the cooldown and while comms work', () => {
  assert.deepEqual(sabotageTile(info(null, T), false, T), { state: 'ready' });
  assert.deepEqual(sabotageTile(info(null, T + 5000), false, T), { state: 'cooling', left: '0:05' });
  assert.deepEqual(sabotageTile(info(null, T), true, T), { state: 'running' });
  assert.deepEqual(sabotageTile(info(null, T + 5000), true, T), { state: 'running' });
});

it('picks the comms-down text by life first, then by role', () => {
  assert.equal(commsVariant(playing({})), 'crew');
  assert.equal(commsVariant(playing({ role: 'saboteur' })), 'saboteur');
  const dead: Partial<Me> = { alive: false, death: { cause: 'killed', seen: true } };
  assert.equal(commsVariant(playing(dead)), 'ghost');
  assert.equal(commsVariant(playing({ ...dead, role: 'saboteur' })), 'ghost');
});

it('has no comms-down text while comms work or outside the round', () => {
  assert.equal(commsVariant(playing({}, { comms_down: false })), null);
  assert.equal(commsVariant({ ...playing({}), phase: { phase: 'reveal', ends_at: T, teammates: [], saboteur_count: 1 } }), null);
});

it('keeps a killed player down only while the round runs and the body is not reported', () => {
  const killed: Partial<Me> = { alive: false, death: { cause: 'killed', seen: true } };
  assert.equal(staysDown(playing({ ...killed, body: true })), true);
  assert.equal(staysDown(playing({ ...killed, body: false })), false);
  assert.equal(staysDown(playing({ alive: false, death: { cause: 'voted_out', seen: true } })), false);
  const ended: PlayerView['phase'] = { phase: 'ended', winner: 'saboteurs', reason: 'kills', won: false, roles: [] };
  assert.equal(staysDown({ ...playing({ ...killed, body: true }), phase: ended }), false);
});
