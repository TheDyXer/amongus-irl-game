import assert from 'node:assert/strict';
import { beforeEach, it } from 'node:test';
import { storePending, takePending } from './pending';

const TOKEN = 'abcdefghijklmnop';

beforeEach(() => {
  const kept = new Map<string, string>();
  Object.defineProperty(globalThis, 'sessionStorage', {
    configurable: true,
    value: {
      getItem: (key: string) => kept.get(key) ?? null,
      setItem: (key: string, value: string) => kept.set(key, value),
      removeItem: (key: string) => kept.delete(key),
    },
  });
});

it('gives the token of a badge or task link once', () => {
  for (const path of [`/b/${TOKEN}`, `/t/${TOKEN}`, `/b/${TOKEN}/`]) {
    storePending(path, 1000);
    assert.equal(takePending(2000), TOKEN, path);
    assert.equal(takePending(2000), null, path);
  }
});

it('forgets the token after 60 s', () => {
  storePending(`/b/${TOKEN}`, 1000);
  assert.equal(takePending(61_000), null);
  assert.equal(takePending(2000), null);
  storePending(`/b/${TOKEN}`, 1000);
  assert.equal(takePending(60_999), TOKEN);
});

it('keeps the newest link', () => {
  storePending(`/b/${TOKEN}`, 1000);
  storePending('/t/ponmlkjihgfedcba', 2000);
  assert.equal(takePending(3000), 'ponmlkjihgfedcba');
});

it('stores nothing from a malformed path', () => {
  const paths = ['/play', '/join', '/b/', '/b/abcdefghijklmno', `/b/${TOKEN}q`, '/b/abcdefghijklmno1', '/b/ABCDEFGHIJKLMNOP', `/x/${TOKEN}`, `/x/b/${TOKEN}`, `/b/${TOKEN}/x`];
  for (const path of paths) {
    storePending(path, 1000);
    assert.equal(takePending(1000), null, path);
  }
});
