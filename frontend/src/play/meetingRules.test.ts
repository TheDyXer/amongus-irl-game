import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type { Color, MeetingPhase, MeetingPlayer, PublicPlayer } from '../api/types';
import { t } from '../i18n';
import { countdownKey, resultRows, voteAgainKey, voteForKey, voteHintKey, voteOpen } from './meetingRules';

const who = (id: string, color: Color): PublicPlayer => ({ id, name: id, color });
const P0 = who('P0', 'red');
const P1 = who('P1', 'blue');
const MAX = who('MAX', 'lime');
const ZOE = who('ZOE', 'pink');

const player = (p: PublicPlayer, voters: PublicPlayer[] = [], alive = true): MeetingPlayer => ({
  player: p,
  alive,
  voted: false,
  vote_count: voters.length,
  voters,
});

const meeting = (over: Partial<MeetingPhase>): MeetingPhase => ({
  stage: 'voting',
  ends_at: 0,
  reason: 'gm',
  caller: null,
  body: null,
  players: [],
  skip_count: 0,
  skip_voters: [],
  my_vote: null,
  can_vote: true,
  vote_again: false,
  result: null,
  ...over,
});

describe('voting', () => {
  it('is open only while the view allows it and no vote is in', () => {
    assert.equal(voteOpen(meeting({})), true);
    assert.equal(voteOpen(meeting({ can_vote: false })), false);
    assert.equal(voteOpen(meeting({ my_vote: { target: 'P0' } })), false);
    assert.equal(voteOpen(meeting({ my_vote: { target: null } })), false, 'a skip is a vote');
  });

  it('tells a voter, one who has voted and a dead player apart', () => {
    assert.equal(voteHintKey(meeting({})), 'meeting.hint_tap');
    assert.equal(voteHintKey(meeting({ can_vote: false, my_vote: { target: null } })), 'meeting.hint_locked');
    assert.equal(voteHintKey(meeting({ can_vote: false })), 'meeting.dead_note');
  });
});

describe('the name of a card', () => {
  it('holds the YOU tag on the own card only', () => {
    assert.equal(t(voteForKey(true), { name: 'MAX' }), 'Vote for MAX, you');
    assert.equal(t(voteForKey(false), { name: 'ZOE' }), 'Vote for ZOE');
  });
});

describe('a vote that a kick took away', () => {
  it('opens the list again and says why', () => {
    const again = meeting({ vote_again: true });
    assert.equal(voteOpen(again), true);
    assert.equal(voteHintKey(again), 'meeting.hint_tap');
    assert.equal(t(voteAgainKey(again) ?? ''), 'Your vote was removed because that player left the game. Vote again.');
  });

  it('says nothing to anybody else', () => {
    assert.equal(voteAgainKey(meeting({})), null);
    assert.equal(voteAgainKey(meeting({ my_vote: { target: 'P0' } })), null);
  });
});

describe('resultRows', () => {
  const names = (phase: MeetingPhase) => resultRows(phase).map((row) => row.player?.name ?? 'skip');

  it('puts the most votes first, keeps the order of equals and has skip last', () => {
    const phase = meeting({
      players: [player(P0), player(P1, [MAX]), player(MAX, [P0, P1]), player(ZOE)],
      skip_count: 3,
      skip_voters: [ZOE],
    });
    assert.deepEqual(names(phase), ['MAX', 'P1', 'P0', 'ZOE', 'skip']);
  });

  it('leaves out the dead, but not one who got votes', () => {
    const phase = meeting({ players: [player(P0, [], false), player(P1), player(MAX, [P1], false)] });
    assert.deepEqual(names(phase), ['MAX', 'P1', 'skip']);
  });

  it('marks every row with the most votes, skip included, and none without a vote', () => {
    const top = (phase: MeetingPhase) => resultRows(phase).map((row) => row.top);
    assert.deepEqual(top(meeting({ players: [player(P0, [P1]), player(P1)], skip_count: 1 })), [true, false, true]);
    assert.deepEqual(top(meeting({ players: [player(P0, [P1]), player(P1)] })), [true, false, false]);
    assert.deepEqual(top(meeting({ players: [player(P0)] })), [false, false]);
  });

  it('marks no player when skip has more votes than the leader', () => {
    const phase = meeting({ players: [player(P0, [P1]), player(P1)], skip_count: 2 });
    assert.deepEqual(resultRows(phase).filter((row) => row.top).map((row) => row.player), [null]);
  });

  it('gives each row its own voters', () => {
    const phase = meeting({ players: [player(P0), player(P1, [MAX, P0])], skip_count: 1, skip_voters: [ZOE] });
    const voters = (id: string | null) => resultRows(phase).find((row) => (row.player?.id ?? null) === id)?.voters.map((v) => v.id);
    assert.deepEqual(voters('P1'), ['MAX', 'P0']);
    assert.deepEqual(voters(null), ['ZOE']);
  });

  it('keeps the counts of anonymous votes', () => {
    const phase = meeting({ players: [{ ...player(P0), vote_count: 2 }], skip_count: 1 });
    assert.deepEqual(resultRows(phase).map((row) => [row.count, row.voters.length]), [[2, 0], [1, 0]]);
  });
});

it('counts down to the next stage, but not on the results and the vote-out', () => {
  assert.equal(countdownKey('gather'), 'meeting.discussion_in');
  assert.equal(countdownKey('discussion'), 'meeting.voting_in');
  assert.equal(countdownKey('voting'), 'meeting.voting_ends');
  assert.equal(countdownKey('results'), null);
  assert.equal(countdownKey('vote_out'), null);
});
