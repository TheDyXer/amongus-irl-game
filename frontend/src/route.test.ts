import assert from 'node:assert/strict';
import { it } from 'node:test';
import { route } from './route';

it('routes every path of CONTRACT section 8', () => {
  assert.deepEqual(route('/'), { kind: 'device' });
  for (const path of ['/gm', '/gm/', '/gm/settings']) assert.deepEqual(route(path), { kind: 'gm' }, path);
  for (const path of ['/join', '/play', '/play/x', '/b/7', '/t/3']) assert.deepEqual(route(path), { kind: 'player' }, path);
  for (const path of ['/gmx', '/x', '/b', '/t']) assert.deepEqual(route(path), { kind: 'soon', what: 'missing' }, path);
});
