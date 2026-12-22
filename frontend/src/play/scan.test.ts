import assert from 'node:assert/strict';
import { it } from 'node:test';
import qrcode from 'qrcode-generator';
import type { ScanResultEvent } from '../api/types';
import { t } from '../i18n';
import { decodeFrame } from './decode';
import { resultTexts, shouldSend, tokenFromQr } from './scan';

const TOKEN = 'abcdefghij234567';

it('takes the token from a badge or task link of any host', () => {
  assert.deepEqual(tokenFromQr(`https://any.example/b/${TOKEN}`), { kind: 'b', token: TOKEN });
  assert.deepEqual(tokenFromQr(`http://192.0.2.1:8740/t/${TOKEN}`), { kind: 't', token: TOKEN });
  assert.deepEqual(tokenFromQr(`https://any.example/b/${TOKEN}?x=1`), { kind: 'b', token: TOKEN });
});

it('refuses every other text', () => {
  for (const text of [
    '',
    TOKEN,
    `/b/${TOKEN}`,
    `https://any.example/join?c=ABCD`,
    `https://any.example/x/${TOKEN}`,
    `https://any.example/b/${TOKEN}/more`,
    `https://any.example/more/b/${TOKEN}`,
    `https://any.example/?next=/b/${TOKEN}`,
    `https://any.example/b/${TOKEN.slice(1)}`,
    `https://any.example/b/${TOKEN}q`,
    `https://any.example/b/1${TOKEN.slice(1)}`,
    `https://any.example/b/${TOKEN.toUpperCase()}`,
  ]) {
    assert.equal(tokenFromQr(text), null, text);
  }
});

it('reads a code out of a camera frame, and nothing out of an empty one', () => {
  const text = `https://any.example/b/${TOKEN}`;
  const code = qrcode(0, 'M');
  code.addData(text);
  code.make();
  const [scale, quiet, modules] = [4, 4, code.getModuleCount()];
  const side = (modules + 2 * quiet) * scale;
  const rgba = new Uint8ClampedArray(side * side * 4).fill(255);
  assert.equal(decodeFrame(rgba, side, side), null);
  for (let y = 0; y < modules * scale; y++) {
    for (let x = 0; x < modules * scale; x++) {
      const at = ((y + quiet * scale) * side + x + quiet * scale) * 4;
      if (code.isDark(Math.floor(y / scale), Math.floor(x / scale))) rgba.fill(0, at, at + 3);
    }
  }
  assert.equal(decodeFrame(rgba, side, side), text);
});

it('ignores the same token for 3 s', () => {
  assert.equal(shouldSend('one', 10_000), true);
  assert.equal(shouldSend('one', 12_999), false);
  assert.equal(shouldSend('two', 12_999), true);
  assert.equal(shouldSend('two', 15_998), false);
  assert.equal(shouldSend('two', 15_999), true);
});

it('names the badge, its holder and the scanned player', () => {
  const shown = (event: Partial<ScanResultEvent>) => {
    const { title, text, params } = resultTexts({ outcome: 'nothing', player: null, number: null, ready_at: null, ...event });
    return [t(title, params), t(text, params)];
  };
  const player = { id: 'p1', name: 'MAX', color: 'red' } as const;
  assert.deepEqual(shown({ outcome: 'badge_taken', number: 7, player }), ['Badge 07 is taken', 'MAX already has this badge.']);
  assert.deepEqual(shown({ outcome: 'kill_cooldown', player, ready_at: 1 }), ['Kill not ready', 'You scanned MAX. Nothing happened.']);
  assert.deepEqual(shown({ outcome: 'linked', number: 12 })[0], 'Badge 12 is yours');
});
