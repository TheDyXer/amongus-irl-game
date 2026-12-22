import assert from 'node:assert/strict';
import { it } from 'node:test';
import { closeOutcome } from '../api/state';
import { t } from '../i18n';
import { closing, joinNotice } from './closing';

/** What the phone does after its socket, open until then, closed with `code`. */
const after = (code: number) => {
  const outcome = closeOutcome(code);
  return closing(outcome === 'retry' ? null : outcome, 0);
};

it('goes to the join page after 4401 and shows "opened elsewhere" after 4409', () => {
  assert.equal(after(4401), 'join');
  assert.equal(after(4409), 'elsewhere');
});

it('stays and lets the client reconnect after a restart or a lost connection', () => {
  for (const code of [1001, 1006, 1012, 4408]) assert.equal(after(code), 'stay');
});

it('asks whether the session still exists when a socket did not even open', () => {
  assert.equal(closing(null, 1), 'check');
  assert.equal(closing(null, 7), 'check');
  assert.equal(closing('replaced', 1), 'elsewhere');
});

it('tells a phone that has lost its player, and says nothing after LEAVE or on a first visit', () => {
  assert.equal(
    t(joinNotice(null, 'lost') ?? ''),
    'You are no longer in the game on this phone. If you did not expect that, ask the game master.',
  );
  assert.equal(joinNotice(null, 'left'), null);
  assert.equal(joinNotice(null, null), null);
});

it('shows why a move link did not work before anything else', () => {
  assert.equal(joinNotice('errors.bad_ticket', null), 'errors.bad_ticket');
  assert.equal(joinNotice('errors.bad_ticket', 'lost'), 'errors.bad_ticket');
});
