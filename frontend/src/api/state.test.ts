import assert from 'node:assert/strict';
import { describe, it, type TestContext } from 'node:test';
import { errorCode, nextPairPoll, pairPollDelay, pairStart } from './http';
import {
  INITIAL,
  backoffDelay,
  closeOutcome,
  connect,
  disconnect,
  linkStale,
  newId,
  parseServerMsg,
  reduce,
  retryPlan,
  send,
  snapshot,
  viewLang,
  viewVolume,
  wake,
} from './state';
import type { ServerMsg, View } from './types';

const mid = () => 0.5;

describe('backoff', () => {
  it('doubles from 0.5 s and caps at 8 s', () => {
    assert.deepEqual([0, 1, 2, 3, 4, 5, 12].map((n) => backoffDelay(n, mid)), [500, 1000, 2000, 4000, 8000, 8000, 8000]);
  });

  it('jitters by at most 30 % either way', () => {
    assert.equal(backoffDelay(0, () => 0), 350);
    assert.equal(backoffDelay(0, () => 1), 650);
    assert.equal(backoffDelay(9, () => 0), 5600);
    assert.equal(backoffDelay(9, () => 1), 10400);
  });

  it('keeps growing while connections fail or drop quickly', () => {
    let attempt = 0;
    const delays: number[] = [];
    for (const connectedMs of [null, null, 3000, null, 9999, null]) {
      const plan = retryPlan(attempt, connectedMs, mid);
      delays.push(plan.delay);
      attempt = plan.attempt;
    }
    assert.deepEqual(delays, [500, 1000, 2000, 4000, 8000, 8000]);
  });

  it('starts over after 10 s connected', () => {
    assert.deepEqual(retryPlan(6, 10_000, mid), { delay: 500, attempt: 1 });
    assert.deepEqual(retryPlan(6, 60_000, mid), { delay: 500, attempt: 1 });
  });
});

describe('close codes', () => {
  it('stops for good on 4401 and 4409 only', () => {
    assert.equal(closeOutcome(4401), 'auth');
    assert.equal(closeOutcome(4409), 'replaced');
    for (const code of [1000, 1001, 1006, 1008, 1012, 4400, 4403, 4408]) assert.equal(closeOutcome(code), 'retry');
  });
});

/** Runs the module's client on fake sockets and a fake clock; `random` is the middle of the jitter. */
function fakeClient(t: TestContext) {
  const sockets: FakeSocket[] = [];
  class FakeSocket {
    static CONNECTING = 0;
    static OPEN = 1;
    readyState = 0;
    sent: string[] = [];
    onopen: (() => void) | null = null;
    onmessage: ((ev: { data: string }) => void) | null = null;
    onclose: ((ev: { code: number }) => void) | null = null;

    constructor(readonly url: string) {
      sockets.push(this);
    }

    send(data: string): void {
      this.sent.push(data);
    }

    close(): void {
      this.readyState = 3;
    }

    open(): void {
      this.readyState = 1;
      this.onopen?.();
    }

    end(code: number): void {
      this.readyState = 3;
      this.onclose?.({ code });
    }
  }
  const before = { WebSocket: globalThis.WebSocket, location: globalThis.location };
  Object.assign(globalThis, { WebSocket: FakeSocket, location: { protocol: 'http:', host: '127.0.0.1:8740' } });
  t.mock.timers.enable({ apis: ['setTimeout', 'setInterval', 'Date'] });
  t.mock.method(Math, 'random', mid);
  t.after(() => {
    disconnect();
    Object.assign(globalThis, before);
  });
  const wait = (ms: number) => {
    // In small steps: during one long tick Date already shows its end.
    for (let left = ms; left > 0; left -= 100) t.mock.timers.tick(Math.min(100, left));
  };
  return { sockets, last: () => sockets[sockets.length - 1], wait };
}

describe('the /ws client', () => {
  for (const code of [4401, 4409]) {
    it(`does not reconnect after ${code}, only when asked again`, (t) => {
      const { sockets, last, wait } = fakeClient(t);
      connect({ as: 'gm' });
      assert.equal(last().url, 'ws://127.0.0.1:8740/ws?as=gm');
      last().open();
      last().end(code);
      wait(120_000);
      assert.equal(sockets.length, 1);
      assert.equal(send({ type: 'use_close' }), null);
      connect({ as: 'gm' });
      assert.equal(sockets.length, 2);
    });
  }

  it('opens one socket however often connect() is called', (t) => {
    const { sockets, last } = fakeClient(t);
    connect({ as: 'gm' });
    connect({ as: 'gm' });
    last().open();
    connect({ as: 'gm' });
    assert.equal(sockets.length, 1);
  });

  it('leaves no timer behind after disconnect()', (t) => {
    const { last } = fakeClient(t);
    const started = [t.mock.method(globalThis, 'setTimeout'), t.mock.method(globalThis, 'setInterval')];
    const cleared = [t.mock.method(globalThis, 'clearTimeout'), t.mock.method(globalThis, 'clearInterval')];
    connect({ as: 'gm' });
    last().open();
    last().end(1006);
    disconnect();
    const ended = new Set<unknown>(cleared.flatMap((m) => m.mock.calls.map((c) => c.arguments[0])));
    for (const m of started) {
      assert.ok(m.mock.callCount() > 0);
      for (const call of m.mock.calls) assert.ok(ended.has(call.result));
    }
  });

  it('sends an action under the id it returns', (t) => {
    const { last } = fakeClient(t);
    connect({ as: 'gm' });
    assert.equal(send({ type: 'unassign_cam', slot: 1 }), null);
    last().open();
    const id = send({ type: 'unassign_cam', slot: 1 });
    assert.deepEqual(last().sent.map((m) => JSON.parse(m)), [{ t: 'act', id, a: { type: 'unassign_cam', slot: 1 } }]);
    assert.match(String(id), /^[0-9a-z]{8}$/);
  });

  it('waits longer after every failure and starts over after 10 s connected', (t) => {
    const { sockets, last, wait } = fakeClient(t);
    const reconnectsAfter = (ms: number) => {
      const before = sockets.length;
      wait(ms - 1);
      assert.equal(sockets.length, before, `earlier than ${ms} ms`);
      wait(1);
      assert.equal(sockets.length, before + 1, `not after ${ms} ms`);
    };
    connect({ as: 'device' });
    last().end(1006);
    reconnectsAfter(500);
    last().end(1006);
    reconnectsAfter(1000);
    last().open();
    wait(9_999);
    last().end(1012);
    reconnectsAfter(2000);
    last().open();
    wait(10_000);
    last().end(1012);
    reconnectsAfter(500);
  });

  it('pings about every 20 s and gives up on a silent socket', (t) => {
    const { sockets, last, wait } = fakeClient(t);
    connect({ as: 'device' });
    last().open();
    wait(44_000);
    assert.deepEqual(last().sent, ['{"t":"ping"}', '{"t":"ping"}']);
    assert.equal(sockets.length, 1);
    wait(7_000);
    assert.equal(sockets.length, 2);
  });
});

describe('the player socket', () => {
  it('counts the sockets that closed without opening, until one opens', (t) => {
    const { last, wait } = fakeClient(t);
    connect({ as: 'player' });
    assert.equal(last().url, 'ws://127.0.0.1:8740/ws?as=player');
    assert.equal(snapshot().unopened, 0);
    last().end(1006);
    assert.equal(snapshot().unopened, 1);
    wait(500);
    last().end(1006);
    assert.equal(snapshot().unopened, 2);
    wait(1000);
    last().open();
    assert.equal(snapshot().unopened, 0);
    last().end(1012);
    assert.equal(snapshot().unopened, 0);
  });

  it('starts the count over when another role connects', (t) => {
    const { last } = fakeClient(t);
    connect({ as: 'player' });
    last().end(1006);
    assert.equal(snapshot().unopened, 1);
    connect({ as: 'gm' });
    assert.equal(snapshot().unopened, 0);
  });

  it('ignores the anonymous view that may come just before 4401', (t) => {
    const { last } = fakeClient(t);
    const hello = JSON.stringify({ t: 'state', now: 1, v: { kind: 'hello', lang: 'en' } satisfies View });
    connect({ as: 'player' });
    last().open();
    last().onmessage?.({ data: hello });
    assert.equal(snapshot().view, null);
    disconnect();
    connect({ as: 'gm' });
    last().open();
    last().onmessage?.({ data: hello });
    assert.equal(snapshot().view?.kind, 'hello');
  });
});

describe('a page that is shown again', () => {
  it('counts a link as stale after more than 5 s of silence', () => {
    assert.equal(linkStale(10_000, 10_000), false);
    assert.equal(linkStale(10_000, 15_000), false);
    assert.equal(linkStale(10_000, 15_001), true);
  });

  it('takes a new socket only when the old one was quiet, and only once', (t) => {
    const { sockets, last, wait } = fakeClient(t);
    connect({ as: 'player' });
    last().open();
    wait(4_000);
    wake();
    assert.equal(sockets.length, 1);
    wait(2_000);
    wake();
    assert.equal(sockets.length, 2);
    // The new one is still on its way.
    wake();
    assert.equal(sockets.length, 2);
    last().open();
    assert.equal(snapshot().connected, true);
  });

  it('does not wait for the next retry', (t) => {
    const { sockets, last, wait } = fakeClient(t);
    connect({ as: 'player' });
    last().open();
    for (let i = 0; i < 4; i++) {
      last().end(1006);
      wait(i < 3 ? 500 * 2 ** i : 0);
    }
    // The retry is 4 s away; the page slept longer than its timers.
    t.mock.timers.setTime(Date.now() + 6_000);
    const before = sockets.length;
    wake();
    assert.equal(sockets.length, before + 1);
  });
});

describe('messages', () => {
  const gm = { kind: 'gm', settings: { lang: 'hu', volume: 40, cams_enabled: true, torch_blink: true } } as View;

  it('parses JSON text frames with a type tag only', () => {
    assert.equal(parseServerMsg('not json'), null);
    assert.equal(parseServerMsg('"state"'), null);
    assert.equal(parseServerMsg('{"now": 1}'), null);
    assert.equal(parseServerMsg(new ArrayBuffer(4)), null);
    assert.deepEqual(parseServerMsg('{"t":"pong","now":5}'), { t: 'pong', now: 5 });
  });

  it('takes the view and the clock offset from state', () => {
    const view: View = { kind: 'hello', lang: 'en' };
    const next = reduce(INITIAL, { t: 'state', now: 10_500, v: view }, 10_000);
    assert.equal(next.view, view);
    assert.equal(next.offset, 500);
    assert.equal(next.lastError, null);
  });

  it('corrects the offset from pong by half the round trip', () => {
    const next = reduce(INITIAL, { t: 'pong', now: 5_000 }, 2_100, 1_900);
    assert.equal(next.offset, 3_000);
    const same = reduce(next, { t: 'pong', now: 5_100 }, 2_200, 1_900);
    assert.equal(same, next);
  });

  it('keeps errors with their ref', () => {
    const next = reduce(INITIAL, { t: 'error', code: 'err.forbidden', ref: 'abc' }, 0);
    assert.deepEqual(next.lastError, { code: 'err.forbidden', ref: 'abc' });
    const again = reduce(next, { t: 'error', code: 'err.forbidden', ref: null }, 0);
    assert.notEqual(again.lastError, next.lastError);
    assert.deepEqual(again.lastError, { code: 'err.forbidden', ref: null });
  });

  it('keeps the last view when an error arrives', () => {
    const s = reduce(INITIAL, { t: 'state', now: 1, v: gm }, 1);
    assert.equal(reduce(s, { t: 'error', code: 'err.slot_empty', ref: 'abc' }, 2).view, gm);
  });

  it('leaves the state alone for events and unknown messages', () => {
    const s = reduce(INITIAL, { t: 'state', now: 1, v: gm }, 1);
    assert.equal(reduce(s, { t: 'event', e: { type: 'paired', view: 'security' } }, 2), s);
    assert.equal(reduce(s, { t: 'later' } as unknown as ServerMsg, 2), s);
  });

  it('reads lang and volume from any view', () => {
    assert.equal(viewLang(gm), 'hu');
    assert.equal(viewVolume(gm), 40);
    assert.equal(viewLang({ kind: 'pairing', status: 'closed', code: null, expires_at: null, lang: 'hu' }), 'hu');
    assert.equal(viewVolume({ kind: 'hello', lang: 'en' }), null);
    assert.equal(viewVolume({ kind: 'player', lang: 'en', volume: 25 } as View), 25);
  });

  it('makes short action ids', () => {
    const ids = new Set(Array.from({ length: 200 }, newId));
    assert.equal(ids.size, 200);
    for (const id of ids) assert.match(id, /^[0-9a-z]{8}$/);
  });
});

describe('http helpers', () => {
  it('maps error bodies to err codes', () => {
    assert.equal(errorCode({ detail: 'err.pin_wrong' }), 'err.pin_wrong');
    assert.equal(errorCode({ detail: 'Not Found' }), 'err.bad_request');
    assert.equal(errorCode({ detail: [{ msg: 'x' }] }), 'err.bad_request');
    assert.equal(errorCode(null), 'err.bad_request');
  });

  it('paces pairing polls under 10 per minute', () => {
    assert.equal(pairPollDelay([], 0), 3000);
    const nine = Array.from({ length: 9 }, (_, i) => i * 3000);
    assert.equal(pairPollDelay(nine.slice(0, 8), 24_000), 3000);
    assert.equal(pairPollDelay(nine, 27_000), 33_000);
    assert.equal(pairPollDelay(nine, 60_000), 3000);
    let t = 0;
    const sent: number[] = [];
    while (t < 300_000) {
      sent.push(t);
      t += pairPollDelay(sent, t);
    }
    for (const at of sent) assert.ok(sent.filter((x) => x >= at && x < at + 60_000).length <= 9);
  });

  it('asks every 3 s while pairing is closed: only other answers count toward the limit', async (t) => {
    let answer = { status: 'closed' };
    let online = true;
    t.mock.timers.enable({ apis: ['Date'], now: 1_000_000 });
    t.mock.method(globalThis, 'fetch', async () => {
      if (!online) throw new TypeError('offline');
      return Response.json(answer);
    });
    for (let i = 0; i < 12; i++) await pairStart();
    online = false;
    for (let i = 0; i < 12; i++) await assert.rejects(pairStart());
    assert.equal(nextPairPoll(), 3000);
    online = true;
    answer = { status: 'pending' };
    for (let i = 0; i < 9; i++) await pairStart();
    assert.equal(nextPairPoll(), 60_000);
  });
});
