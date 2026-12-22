import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { describe, it } from 'node:test';
import { runInNewContext } from 'node:vm';
import { canPush, keyBytes } from './push';

describe('canPush', () => {
  it('needs a secure page and a PushManager', () => {
    assert.equal(canPush({ secure: false, hasPushManager: true }), false);
    assert.equal(canPush({ secure: true, hasPushManager: false }), false);
    assert.equal(canPush({ secure: true, hasPushManager: true }), true);
  });
});

describe('keyBytes', () => {
  it('reads the 65 bytes of a public key', () => {
    const key = Buffer.from([4, ...Array.from({ length: 64 }, (_, i) => 255 - i)]);
    const text = key.toString('base64url');
    assert.match(text, /[-_]/);
    assert.equal(keyBytes(text).length, 65);
    assert.deepEqual(Buffer.from(keyBytes(text)), key);
  });
});

describe('service worker', () => {
  type Listener = (event: object) => void;

  /** Runs sw.js with these pages open. */
  function worker(urls: string[]) {
    const listeners: Record<string, Listener> = {};
    const shown: { title: string; options: object }[] = [];
    const opened: string[] = [];
    const pages = urls.map((url) => ({ url, focus: () => opened.push(`focus ${url}`) }));
    const self = {
      addEventListener: (name: string, listener: Listener) => (listeners[name] = listener),
      registration: { showNotification: (title: string, options: object) => shown.push({ title, options }) },
      clients: { matchAll: () => Promise.resolve(pages), openWindow: (url: string) => opened.push(`open ${url}`) },
    };
    runInNewContext(readFileSync(new URL('../../public/sw.js', import.meta.url), 'utf8'), { self, URL });
    const fire = async (name: string, event: object) => {
      let done: unknown;
      listeners[name]({ ...event, waitUntil: (promise: unknown) => (done = promise) });
      await done;
    };
    return { shown, opened, fire };
  }

  it('has a text for every message in both languages', async () => {
    const { shown, fire } = worker([]);
    for (const lang of ['en', 'hu']) {
      for (const t of ['killed', 'meeting']) await fire('push', { data: { json: () => ({ t, lang }) } });
    }
    assert.equal(new Set(shown.map(({ title }) => title)).size, 4);
    for (const { title, options } of shown) {
      assert.ok(title);
      const { body, tag, renotify } = options as NotificationOptions & { renotify: boolean };
      assert.ok(body);
      assert.deepEqual([tag, renotify], ['aui', true]);
    }
  });

  it('always shows something, whatever comes', async () => {
    const { shown, fire } = worker([]);
    const json = (value: unknown) => ({ data: { json: () => value } });
    await fire('push', json({ t: 'meeting', lang: 'en' }));
    await fire('push', json({ t: 'meeting', lang: 'xx' }));
    const [english, unknown] = shown.splice(0);
    assert.deepEqual(unknown, english);

    const notJson = { data: { json: () => JSON.parse('meeting') } };
    const odd = [{ data: null }, notJson, json(null), json({ t: 'party', lang: 'hu' }), json({ t: 'toString', lang: 'en' })];
    for (const event of odd) await fire('push', event);
    assert.equal(shown.length, odd.length);
    for (const { title, options } of shown) {
      const { body, tag } = options as NotificationOptions;
      assert.deepEqual([title, body, tag], ['Sus House', 'Open the game.', 'aui']);
    }
  });

  it('goes back to the open game, or opens it', async () => {
    const tap = { notification: { close: () => {} } };
    const open = worker(['https://game.example/gm', 'https://game.example/play']);
    await open.fire('notificationclick', tap);
    assert.deepEqual(open.opened, ['focus https://game.example/play']);
    const closed = worker(['https://game.example/gm']);
    await closed.fire('notificationclick', tap);
    assert.deepEqual(closed.opened, ['open /play']);
  });
});
