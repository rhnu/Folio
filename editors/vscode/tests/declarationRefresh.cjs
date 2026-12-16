const assert = require('node:assert/strict');
const { test } = require('node:test');
const { DeclarationRefresh } = require('../out/declarationRefresh.js');

test('a burst of project generations refreshes each changed project once', () => {
  const refresh = new DeclarationRefresh();
  assert.equal(refresh.request('a', 4), true);
  assert.equal(refresh.request('b', 1), true);
  assert.equal(refresh.request('a', 5), true);
  assert.equal(refresh.request('a', 5), false);
  assert.equal(refresh.request('a', 3), false);
  assert.deepEqual(refresh.take(), new Set(['a', 'b']));
  assert.equal(refresh.take().size, 0);
  assert.equal(refresh.request('b', 1), false);
  assert.equal(refresh.request('b', 2), true);
  assert.deepEqual(refresh.take(), new Set(['b']));
});

test('reconnect discards pending work and accepts restarted generations', () => {
  const refresh = new DeclarationRefresh();
  refresh.request('a', 20);
  refresh.reset();
  assert.equal(refresh.take().size, 0);
  assert.equal(refresh.request('a', 1), true);
  assert.deepEqual(refresh.take(), new Set(['a']));
});

test('removal retires the old API and re-creation can refresh it independently', () => {
  const refresh = new DeclarationRefresh();
  refresh.request('b', 5);
  refresh.request('a', 4);
  refresh.take();
  refresh.remove('a');
  assert.deepEqual(refresh.take(), new Set(['a']));
  assert.equal(refresh.request('a', 1), true);
  assert.equal(refresh.request('b', 4), false);
});

test('malformed generations cannot suppress a later valid refresh', () => {
  const refresh = new DeclarationRefresh();
  for (const generation of [-1, 1.5, NaN, Infinity, '3', null]) {
    assert.equal(refresh.request('a', generation), false);
  }
  assert.equal(refresh.take().size, 0);
  assert.equal(refresh.request('a', 0), true);
});
