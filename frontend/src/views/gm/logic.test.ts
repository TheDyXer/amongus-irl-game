import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { describe, it } from 'node:test';
import type { CamSlot, GameLogEntry, GameSettings, GmGame, GmPlayer } from '../../api/types';
import { t } from '../../i18n';
import {
  ago,
  badgeIsTaken,
  camStatus,
  canUndoKill,
  changesClosedSelect,
  codeKey,
  hasMoved,
  logLine,
  mmss,
  moveTimeLeft,
  movingPlayer,
  newPinProblem,
  normalizeToken,
  parseHostPort,
  pinInput,
  playerNote,
  playerState,
  settingsPatch,
  sortPending,
  stageSettled,
  startedAt,
  startProblem,
  tapSettings,
  torchKey,
  validToken,
} from './logic';

const slot = (over: Partial<CamSlot>): CamSlot => ({
  slot: 1,
  gen: 1,
  room: '',
  phone: { id: 'mdns:A', name: 'A', host: '192.168.1.5', port: 4747, manual: false },
  link: 'streaming',
  signal: 'live',
  fps: 15,
  last_frame_at: null,
  battery: null,
  torch: 'unknown',
  torch_state: 'off',
  error_code: null,
  ...over,
});

describe('camera status', () => {
  it('maps link and signal to a pill', () => {
    assert.equal(camStatus(slot({ link: 'idle', phone: null, signal: 'offline' })).key, 'gm.cam_empty');
    assert.equal(camStatus(slot({ link: 'disabled', signal: 'offline' })).key, 'gm.cam_off');
    assert.equal(camStatus(slot({ link: 'busy', signal: 'offline' })).tone, 'danger');
    assert.equal(camStatus(slot({})).tone, 'ok');
    assert.equal(camStatus(slot({})).key, 'gm.cam_live');
    assert.equal(camStatus(slot({ signal: 'lost' })).key, 'monitor.signal_lost');
    assert.equal(camStatus(slot({ link: 'backoff', signal: 'lost' })).key, 'monitor.signal_lost');
    assert.equal(camStatus(slot({ link: 'connecting', signal: 'offline' })).key, 'gm.cam_connecting');
    assert.equal(camStatus(slot({ link: 'backoff', signal: 'offline' })).key, 'gm.cam_retrying');
    assert.equal(camStatus(slot({ signal: 'offline' })).key, 'gm.cam_no_signal');
  });

  it('flags an unknown torch state before the capability', () => {
    assert.equal(torchKey(slot({ torch: 'ready', torch_state: 'unknown' })).key, 'gm.torch_state_unknown');
    assert.equal(torchKey(slot({ torch: 'pro_required' })).key, 'gm.torch_pro');
    assert.equal(torchKey(slot({})).key, 'gm.torch_checking');
  });
});

describe('formatting', () => {
  it('formats countdowns', () => {
    assert.equal(mmss(300_000), '5:00');
    assert.equal(mmss(61_001), '1:02');
    assert.equal(mmss(9_000), '0:09');
    assert.equal(mmss(-5), '0:00');
  });

  it('picks an age unit', () => {
    assert.deepEqual(ago(2_000), { key: 'gm.ago_now', n: 0 });
    assert.deepEqual(ago(12_500), { key: 'gm.ago_s', n: 12 });
    assert.deepEqual(ago(125_000), { key: 'gm.ago_min', n: 2 });
    assert.deepEqual(ago(3 * 3600_000), { key: 'gm.ago_h', n: 3 });
    assert.deepEqual(ago(3 * 86_400_000), { key: 'gm.ago_d', n: 3 });
  });

  it('routes server codes to their namespace', () => {
    assert.equal(codeKey('err.cam_busy'), 'errors.cam_busy');
    assert.equal(codeKey('gm.toast.paired'), 'gm.toast.paired');
  });

  it('sorts pending requests by age, then code', () => {
    const p = (code: string, created_at: number) => ({ code, created_at, expires_at: 0, address: null, hint: '' });
    assert.deepEqual(sortPending([p('KQXT', 5), p('ACDE', 9), p('FHJK', 5)]).map((x) => x.code), ['FHJK', 'KQXT', 'ACDE']);
  });
});

describe('input parsing', () => {
  it('reads host and optional port', () => {
    assert.deepEqual(parseHostPort(' 192.168.1.73 '), { host: '192.168.1.73', port: 4747 });
    assert.deepEqual(parseHostPort('192.168.1.73:8080'), { host: '192.168.1.73', port: 8080 });
    for (const bad of ['', '192.168.11', '192.168.1.256', 'phone.local', '192.168.1.7:0', '192.168.1.7:70000', '1.2.3.4:5:6', '01.2.3.4']) {
      assert.equal(parseHostPort(bad), null, bad);
    }
  });

  it('checks a new PIN', () => {
    assert.equal(newPinProblem('12345', '12345'), 'gm.pin_rule');
    assert.equal(newPinProblem('123456', '123457'), 'gm.pin_mismatch');
    assert.equal(newPinProblem('123456', '123456'), null);
  });

  it('cleans PIN and token input', () => {
    assert.equal(pinInput('12a34 5678 9'), '12345678');
    assert.equal(normalizeToken(' kqxt-acde '), 'KQXTACDE');
    assert.ok(validToken('KQXTACDE'));
    assert.ok(!validToken('KQXTACDB'));
    assert.ok(!validToken('KQXTACD'));
  });
});

const SETTINGS: GameSettings = {
  saboteurs: 0,
  kill_cooldown_s: 60,
  kill_delay_min_s: 10,
  kill_delay_max_s: 20,
  emergency_meetings: 1,
  emergency_cooldown_s: 30,
  gather_s: 45,
  discussion_s: 90,
  voting_s: 60,
  reveal_role: true,
  anonymous_votes: false,
  sabotage_cooldown_s: 60,
  tasks_per_player: 4,
};

describe('game settings', () => {
  const patch = (change: Partial<GameSettings>) => settingsPatch(SETTINGS, { ...SETTINGS, ...change });

  it('sends only what changed', () => {
    assert.deepEqual(patch({}), {});
    assert.deepEqual(patch({ voting_s: 75, reveal_role: false }), { voting_s: 75, reveal_role: false });
  });

  it('clamps every number to its range', () => {
    const low = { saboteurs: -1, kill_cooldown_s: 0, kill_delay_min_s: -5, emergency_meetings: -1, emergency_cooldown_s: -5 };
    assert.deepEqual(patch(low), { kill_cooldown_s: 10, kill_delay_min_s: 0, emergency_meetings: 0, emergency_cooldown_s: 0 });
    assert.deepEqual(patch({ gather_s: -5, discussion_s: -5, voting_s: 0, sabotage_cooldown_s: 0, tasks_per_player: -1 }), {
      gather_s: 0,
      discussion_s: 0,
      voting_s: 15,
      sabotage_cooldown_s: 10,
      tasks_per_player: 0,
    });
    const high = Object.fromEntries(Object.entries(SETTINGS).map(([key, value]) => [key, typeof value === 'number' ? 999 : value]));
    assert.deepEqual(patch(high), {
      saboteurs: 3,
      kill_cooldown_s: 120,
      kill_delay_min_s: 60,
      kill_delay_max_s: 90,
      emergency_meetings: 3,
      emergency_cooldown_s: 120,
      gather_s: 120,
      discussion_s: 300,
      voting_s: 300,
      sabotage_cooldown_s: 180,
      tasks_per_player: 8,
    });
  });

  it('keeps the longest kill delay at or above the shortest', () => {
    assert.deepEqual(patch({ kill_delay_min_s: 25 }), { kill_delay_min_s: 25, kill_delay_max_s: 25 });
    assert.deepEqual(patch({ kill_delay_max_s: 5 }), { kill_delay_max_s: 10 });
  });
});

describe('a tap on a setting', () => {
  it('sends the way back too, before the server has answered', () => {
    assert.deepEqual(tapSettings(SETTINGS, null, { voting_s: 75 }), { voting_s: 75 });
    assert.deepEqual(tapSettings(SETTINGS, { voting_s: 75 }, { voting_s: 60 }), { voting_s: 60 });
    assert.deepEqual(tapSettings(SETTINGS, { reveal_role: false }, { reveal_role: true }), { reveal_role: true });
  });

  it('sends only the tapped key, and the other kill delay when it has to move', () => {
    assert.deepEqual(tapSettings(SETTINGS, { voting_s: 75 }, { gather_s: 50 }), { gather_s: 50 });
    assert.deepEqual(tapSettings(SETTINGS, { kill_delay_min_s: 20 }, { kill_delay_min_s: 25 }), { kill_delay_min_s: 25, kill_delay_max_s: 25 });
  });
});

describe('badge picker keys', () => {
  const key = (name: string, over = {}) => changesClosedSelect({ key: name, altKey: false, ctrlKey: false, metaKey: false, ...over });

  it('holds back what changes a closed list', () => {
    for (const name of ['ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight', 'PageUp', 'PageDown', 'Home', 'End', '0', '7']) assert.ok(key(name), name);
  });

  it('lets through what opens it, leaves it or belongs to the browser', () => {
    for (const name of [' ', 'Enter', 'Tab', 'Escape', 'F4']) assert.ok(!key(name), name);
    assert.ok(!key('ArrowDown', { altKey: true }));
    assert.ok(!key('r', { ctrlKey: true }));
  });
});

describe('start button', () => {
  it('gives the first problem as the reason', () => {
    assert.equal(startProblem({ phase: 'lobby', start_problems: ['err.too_few_players', 'err.badge_missing'] }), 'errors.too_few_players');
    assert.equal(startProblem({ phase: 'lobby', start_problems: [] }), null);
  });

  it('works only in the lobby', () => {
    assert.equal(startProblem({ phase: 'playing', start_problems: [] }), 'errors.not_in_lobby');
  });
});

describe('game log', () => {
  const entry = (code: string, params: Record<string, string> = {}, at = 0): GameLogEntry => ({ at, code, params });

  it('has a line for a kill and a vote-out', () => {
    const kill = { killer: 'P0', victim: 'P1' };
    assert.deepEqual(logLine(entry('game.log.kill', kill)), { key: 'gm.log_kill', params: kill });
    assert.deepEqual(logLine(entry('game.log.voted_out', { name: 'P1' })), { key: 'gm.log_voted_out', params: { name: 'P1' } });
  });

  it('tells apart what the server puts into the params', () => {
    const key = (code: string, params: Record<string, string>) => logLine(entry(`game.log.${code}`, params)).key;
    assert.equal(key('vote', { name: 'P0', target: 'P1' }), 'gm.log_vote');
    assert.equal(key('vote', { name: 'P0', target: '' }), 'gm.log_vote_skip');
    assert.equal(key('sabotage', { name: 'P0' }), 'gm.log_sabotage');
    assert.equal(key('sabotage', { name: '' }), 'gm.log_sabotage_gm');
    assert.equal(key('meeting', { reason: 'button', name: 'P0' }), 'gm.log_meeting_button');
    assert.equal(key('meeting', { reason: 'body', name: 'P0' }), 'gm.log_meeting_body');
    assert.equal(key('meeting', { reason: 'gm', name: '' }), 'gm.log_meeting_gm');
    assert.equal(key('started', { players: '8', saboteurs: '2' }), 'gm.log_started');
    assert.equal(key('started', { players: '4', saboteurs: '1' }), 'gm.log_started_one_saboteur');
    assert.equal(key('ended', { winner: 'crew' }), 'gm.log_ended_crew');
    assert.equal(key('ended', { winner: 'saboteurs' }), 'gm.log_ended_saboteurs');
  });

  it('has a text for every code of the contract', () => {
    const section = readFileSync(new URL('../../../../docs/CONTRACT-PHASE2.md', import.meta.url), 'utf8');
    const codes = section.match(/`game\.log\.\{([^}]+)\}`/)?.[1].split(/,\s*/) ?? [];
    assert.ok(codes.length >= 14);
    const texts = JSON.parse(readFileSync(new URL('../../i18n/en/gm.json', import.meta.url), 'utf8'));
    for (const code of codes) {
      const { key } = logLine(entry(`game.log.${code}`));
      assert.ok(key.startsWith('gm.') && texts[key.slice(3)], `${code}: ${key}`);
    }
  });

  it('tells of a round that goes on and of a move to another phone', () => {
    const line = (code: string) => {
      const { key, params } = logLine(entry(code, { name: 'ZOE' }));
      return t(key, params);
    };
    assert.equal(line('game.log.reopened'), 'The round goes on: ZOE is back');
    assert.equal(line('game.log.moved'), 'ZOE moved to another phone');
    assert.equal(line('game.log.relinked'), 'ZOE went on in another browser with their player code');
  });

  it('shows the code of an entry it does not know', () => {
    assert.deepEqual(logLine(entry('game.log.new')), { key: 'game.log.new', params: {} });
  });

  it('finds the start of the last game', () => {
    const started = (at: number) => entry('game.log.started', {}, at);
    assert.equal(startedAt([started(5), entry('game.log.ended', {}, 8), started(20), entry('game.log.kill', {}, 30)]), 20);
    assert.equal(startedAt([entry('game.log.kill', {}, 30)]), null);
  });
});

const player = (over: Partial<GmPlayer>): GmPlayer => ({
  player: { id: '1', name: 'P1', color: 'red' },
  badge: 1,
  short_code: 'ACDEFH',
  role: 'crew',
  alive: true,
  cause: null,
  body: false,
  dying_at: null,
  connected: true,
  kill_ready_at: null,
  meetings_left: 1,
  push: false,
  ...over,
});
const dead = (over: Partial<GmPlayer>) => player({ alive: false, ...over });

describe('player state', () => {
  it('shows a pending kill with its time', () => {
    assert.deepEqual(playerState(player({ dying_at: 9_000 }), 2_000), { key: 'gm.state_dying', params: { time: '0:07' }, tone: 'warn' });
    assert.equal(playerState(player({}), 0).key, 'gm.state_alive');
  });

  it('tells an unreported body from a ghost, and names the cause', () => {
    assert.equal(playerState(dead({ cause: 'killed', body: true }), 0).key, 'gm.state_body');
    assert.equal(playerState(dead({ cause: 'killed' }), 0).key, 'gm.state_ghost');
    assert.equal(playerNote(dead({ cause: 'killed' }), 'playing', 0)?.key, 'gm.cause_killed');
    assert.equal(playerNote(dead({ cause: 'voted_out' }), 'playing', 0)?.key, 'gm.cause_voted_out');
    assert.equal(playerState(dead({ cause: 'kicked' }), 0).key, 'gm.state_kicked');
  });

  it('shows the kill cooldown only while the round runs', () => {
    const saboteur = player({ role: 'saboteur', kill_ready_at: 60_000 });
    assert.deepEqual(playerNote(saboteur, 'playing', 7_000), { key: 'gm.kill_in', params: { time: '0:53' } });
    assert.equal(playerNote(saboteur, 'playing', 60_000)?.key, 'gm.kill_ready');
    assert.deepEqual(playerNote(saboteur, 'meeting', 7_000), { key: 'gm.meetings_left', params: { count: 1 } });
  });
});

describe('badge picker', () => {
  const other = (over: Partial<GmPlayer> = {}) => player({ player: { id: '2', name: 'P2', color: 'blue' }, badge: 2, ...over });

  it('takes no badge from another player while a round runs', () => {
    const players = [player({}), other()];
    for (const phase of ['reveal', 'playing', 'meeting', 'ended'] as const) {
      assert.equal(badgeIsTaken({ phase, players }, '2', '1'), true, phase);
      assert.equal(badgeIsTaken({ phase, players }, '1', '1'), false, 'the own one');
      assert.equal(badgeIsTaken({ phase, players }, null, '1'), false, 'a free one');
    }
    assert.equal(badgeIsTaken({ phase: 'lobby', players }, '2', '1'), false);
  });

  it('counts the badge of a dead player, not of a kicked one', () => {
    const holds = (over: Partial<GmPlayer>) => badgeIsTaken({ phase: 'playing', players: [player({}), other(over)] }, '2', '1');
    assert.equal(holds({ alive: false, cause: 'killed', body: true }), true);
    assert.equal(holds({ alive: false, cause: 'kicked' }), false);
  });
});

describe('skip stage', () => {
  it('waits a second after a new stage has begun', () => {
    assert.equal(stageSettled(5_000, 5_000), false);
    assert.equal(stageSettled(5_000, 5_999), false);
    assert.equal(stageSettled(5_000, 6_000), true);
  });
});

describe('undo kill', () => {
  const killed = dead({ cause: 'killed' });
  const [crew, saboteur] = [player({}), player({ role: 'saboteur' })];
  type Round = Pick<GmGame, 'phase' | 'winner' | 'reason' | 'players'>;
  const ended = (winner: GmGame['winner'], reason: GmGame['reason'], ...players: GmPlayer[]): Round => ({ phase: 'ended', winner, reason, players });

  it('is there for a dying or a killed player while the round runs', () => {
    const playing: Round = { phase: 'playing', winner: null, reason: null, players: [saboteur, crew, crew, killed] };
    assert.equal(canUndoKill(player({ dying_at: 9_000 }), playing), true);
    assert.equal(canUndoKill(killed, playing), true);
    assert.equal(canUndoKill(killed, { ...playing, phase: 'meeting' }), true);
    assert.equal(canUndoKill(crew, playing), false);
    assert.equal(canUndoKill(dead({ cause: 'voted_out' }), playing), false);
    assert.equal(canUndoKill(dead({ cause: 'kicked' }), playing), false);
  });

  it('is there for a killed player after an end by kills', () => {
    const round = ended('saboteurs', 'kills', saboteur, crew, killed);
    assert.equal(canUndoKill(killed, round), true);
    assert.equal(canUndoKill(dead({ cause: 'voted_out' }), round), false);
    assert.equal(canUndoKill(dead({ cause: 'kicked' }), round), false);
    assert.equal(canUndoKill(crew, round), false);
  });

  it('stays there when a kick after that end leaves fewer saboteurs than crew', () => {
    const kicked = dead({ cause: 'kicked', role: 'saboteur' });
    assert.equal(canUndoKill(killed, ended('saboteurs', 'kills', kicked, saboteur, crew, crew, killed)), true);
  });

  it('is not there after an end by votes, by tasks or by the game master', () => {
    const out = dead({ cause: 'voted_out', role: 'saboteur' });
    assert.equal(canUndoKill(killed, ended('crew', 'votes', out, crew, crew, killed)), false);
    assert.equal(canUndoKill(killed, ended('crew', 'tasks', saboteur, crew, crew, killed)), false);
    assert.equal(canUndoKill(killed, ended('crew', 'gm', saboteur, crew, crew, killed)), false);
    assert.equal(canUndoKill(killed, ended('saboteurs', 'gm', saboteur, crew, killed)), false);
  });
});

describe('move to another phone', () => {
  const ticket = { player_id: '1', expires_at: 300_000 };

  it('shows the code of a player until it expires', () => {
    assert.equal(movingPlayer(ticket, [player({})], 299_999)?.name, 'P1');
    assert.equal(movingPlayer(ticket, [player({})], 300_000), null);
  });

  it('ends with the player', () => {
    assert.equal(movingPlayer(ticket, [], 0), null);
    assert.equal(movingPlayer(ticket, [dead({ cause: 'kicked' })], 0), null);
    assert.equal(movingPlayer(ticket, [dead({ cause: 'killed' })], 0)?.name, 'P1');
  });
  it('shows at most the 5 minutes that a ticket lasts, and nothing below zero', () => {
    assert.equal(moveTimeLeft(300_900, 0), '5:00');
    assert.equal(moveTimeLeft(300_000, 1_000), '4:59');
    assert.equal(moveTimeLeft(300_000, 301_000), '0:00');
  });

  it('is done when the log gets a new move of this player', () => {
    const moved = (name: string, at: number): GameLogEntry => ({ at, code: 'game.log.moved', params: { name } });
    const before = [moved('P1', 10), { at: 20, code: 'game.log.death', params: { name: 'P1' } }];
    assert.equal(hasMoved('P1', before, before), false, 'an older move');
    assert.equal(hasMoved('P1', before, [...before, moved('P2', 30)]), false, 'somebody else');
    assert.equal(hasMoved('P1', before, [...before, { at: 30, code: 'game.log.death', params: { name: 'P1' } }]), false, 'another entry');
    assert.equal(hasMoved('P1', before, [...before, moved('P1', 30)]), true);
    assert.equal(hasMoved('P1', [], [moved('P1', 30)]), true);
  });
});
