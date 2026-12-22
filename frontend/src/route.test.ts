import assert from 'node:assert/strict';
import { it } from 'node:test';
import { route } from './route';

it('routes every path of CONTRACT section 8', () => {
  assert.deepEqual(route('/'), { kind: 'device' });
  for (const path of ['/gm', '/gm/', '/gm/settings']) assert.deepEqual(route(path), { kind: 'gm' }, path);
  for (const path of ['/join', '/play', '/play/x']) assert.deepEqual(route(path), { kind: 'soon', what: 'player' }, path);
  assert.deepEqual(route('/b/7'), { kind: 'soon', what: 'badge' });
  assert.deepEqual(route('/t/3'), { kind: 'soon', what: 'task' });
  for (const path of ['/gmx', '/x', '/b']) assert.deepEqual(route(path), { kind: 'soon', what: 'missing' }, path);
});
