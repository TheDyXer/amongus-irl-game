import assert from 'node:assert/strict';
import { it } from 'node:test';
import type { Me, PlayerPhase, PlayerView } from '../api/types';
import { screenFor } from './screen';

const phases: Record<PlayerPhase['phase'], PlayerPhase> = {
  lobby: { phase: 'lobby', players: [], free_colors: [], min_players: 4, max_players: 15 },
  reveal: { phase: 'reveal', ends_at: 9000, teammates: [], saboteur_count: 1 },
  playing: { phase: 'playing', comms_down: false, saboteur: null, tasks: null, task_bar: null },
  meeting: {
    phase: 'meeting', stage: 'gather', ends_at: 9000, reason: 'button', caller: null, body: null, players: [],
    skip_count: 0, skip_voters: [], my_vote: null, can_vote: false, vote_again: false, result: null,
  },
  ended: { phase: 'ended', winner: 'crew', reason: 'votes', won: true, roles: [] },
};

function screen(phase: PlayerPhase['phase'], me: Partial<Me> = {}) {
  const view: PlayerView = {
    lang: 'en',
    volume: 0,
    me: { id: 'p0', name: 'P0', color: 'teal', badge: 7, short_code: 'ACDEFH', role: 'crew', alive: true, death: null, body: false, meetings_left: 1, push: false, ...me },
    phase: phases[phase],
  };
  return screenFor(view);
}

it('shows a living player the screen of the phase', () => {
  assert.equal(screen('lobby', { role: null }), 'lobby');
  assert.equal(screen('reveal'), 'reveal');
  assert.equal(screen('playing'), 'crew');
  assert.equal(screen('playing', { role: 'saboteur' }), 'saboteur');
  assert.equal(screen('meeting'), 'meeting');
  assert.equal(screen('ended'), 'ended');
});

it('shows a killed player the death until it is seen, except in a meeting and after the end', () => {
  const me: Partial<Me> = { alive: false, death: { cause: 'killed', seen: false } };
  assert.equal(screen('playing', me), 'killed');
  assert.equal(screen('playing', { ...me, role: 'saboteur' }), 'killed');
  assert.equal(screen('reveal', me), 'killed');
  assert.equal(screen('meeting', me), 'meeting');
  assert.equal(screen('ended', me), 'ended');
});

it('makes a dead player a ghost afterwards', () => {
  assert.equal(screen('playing', { alive: false, death: { cause: 'killed', seen: true } }), 'ghost');
  assert.equal(screen('playing', { alive: false, role: 'saboteur', death: { cause: 'voted_out', seen: true } }), 'ghost');
  assert.equal(screen('playing', { alive: false, death: { cause: 'voted_out', seen: false } }), 'ghost');
  assert.equal(screen('meeting', { alive: false, death: { cause: 'killed', seen: true } }), 'meeting');
});
