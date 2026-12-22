import assert from 'node:assert/strict';
import { it } from 'node:test';
import { ticketFrom, validTicket } from './ticket';

const TICKET = 'Ab-_'.repeat(10) + 'x9Z';

it('takes a ticket of 43 base64url characters', () => {
  assert.equal(TICKET.length, 43);
  assert.equal(validTicket(TICKET), true);
});

it('refuses every other text', () => {
  for (const text of ['', TICKET.slice(1), `${TICKET}a`, `${TICKET.slice(1)}+`, `${TICKET.slice(1)}/`, `${TICKET.slice(1)}=`, `${TICKET.slice(1)} `, `${TICKET}\n`]) {
    assert.equal(validTicket(text), false, JSON.stringify(text));
  }
});

it('takes the ticket out of a move link', () => {
  assert.deepEqual(ticketFrom('/join', `?m=${TICKET}`), { ticket: TICKET, address: '/join' });
  assert.deepEqual(ticketFrom('/join', `?c=K7QP&m=${TICKET}&x=1`), { ticket: TICKET, address: '/join?c=K7QP&x=1' });
});

it('leaves every other address alone', () => {
  assert.equal(ticketFrom('/join', ''), null);
  assert.equal(ticketFrom('/join', '?c=K7QP'), null);
  assert.equal(ticketFrom('/play', `?m=${TICKET}`), null);
});

it('takes a malformed ticket out too, as a bad one', () => {
  assert.deepEqual(ticketFrom('/join', '?m='), { ticket: null, address: '/join' });
  assert.deepEqual(ticketFrom('/join', `?m=${TICKET}a&c=K7QP`), { ticket: null, address: '/join?c=K7QP' });
});
