import { spawn } from 'node:child_process';
import { createWriteStream, mkdirSync, rmSync } from 'node:fs';
import { join, resolve } from 'node:path';

/** Everything a run writes. */
export const OUT = resolve(process.env.AUI_E2E_DIR ?? join(import.meta.dirname, 'out'));
export const LAN = 'http://127.0.0.1:18750';
export const PUBLIC = 'http://localhost:18751';

/** Playwright's global setup: starts the built server on an empty data folder. The returned function stops it, also
 * after a failed test. */
export default async function start() {
  const root = join(import.meta.dirname, '..');
  const data = join(OUT, 'e2e-data');
  rmSync(data, { recursive: true, force: true });
  mkdirSync(data, { recursive: true });

  const server = spawn(join(root, 'target/debug/aui-server'), {
    env: {
      ...process.env,
      NO_COLOR: '1',
      AUI_DATA_DIR: data,
      AUI_STATIC_DIR: join(root, 'frontend/dist'),
      AUI_LAN_BIND: '127.0.0.1:18750',
      AUI_PUBLIC_BIND: '127.0.0.1:18751',
      AUI_PUBLIC_URL: PUBLIC,
      AUI_RELAY_MODE: 'off',
      AUI_VAPID_SUBJECT: '',
    },
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  const exited = new Promise<void>((done) => server.once('close', () => done()));
  process.once('exit', () => server.kill());
  const log = createWriteStream(join(OUT, 'server.log'));
  server.stdout.pipe(log);
  server.stderr.pipe(log);
  const stop = async () => {
    server.kill();
    await exited;
  };

  let output = '';
  const token = await new Promise<string>((found, fail) => {
    const deadline = setTimeout(() => fail(new Error('the server printed no setup code in 20 s')), 20_000);
    const done = () => clearTimeout(deadline);
    server.stdout.on('data', (chunk) => {
      output += chunk;
      const match = /setup token: (\w+)/.exec(output);
      if (match) (done(), found(match[1]));
    });
    server.once('error', (error) => (done(), fail(error)));
    server.once('close', (code) => (done(), fail(new Error(`the server stopped with ${code}, see server.log`))));
  }).catch(async (error) => {
    if (server.pid) await stop();
    throw error;
  });
  process.env.AUI_E2E_SETUP_TOKEN = token; // the workers inherit it
  return stop;
}
