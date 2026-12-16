const assert = require('node:assert/strict');
const { test } = require('node:test');
const { ServerStatusTracker, statusLabel } = require('../out/serverStatus.js');
const { declarationProject } = require('../out/editorOptions.js');

const a = 'file:///Test/A/First.psc';
const b = 'file:///Test/B/Second.psc';
const loading = { project: 'a', manifest: 'file:///Test/A/folio.toml',
  state: 'loading', phase: 'Declarations', message: 'Reading APIs', completed: 12, total: 40, generation: 7 };
const ready = { project: 'b', manifest: 'file:///Test/B/folio.toml',
  state: 'ready', phase: 'Ready', message: 'Ready', generation: 1 };

test('project progress and generations are scoped to the owner of each document', () => {
  const tracker = new ServerStatusTracker();
  tracker.assign(a, 'a');
  tracker.assign(b, 'b');
  assert.equal(tracker.accept(loading), true);
  assert.equal(tracker.accept(ready), true);
  assert.match(statusLabel(tracker.status(a)), /Reading APIs.*12\/40/);
  assert.equal(tracker.accept({ ...loading, state: 'ready', generation: 6 }), false);
  assert.equal(tracker.status(a).state, 'loading');
  assert.equal(tracker.status(b).state, 'ready');
  assert.equal(tracker.deferAutomaticFeatures(a), true);
  assert.equal(tracker.deferAutomaticFeatures(b), false);
  assert.equal(tracker.accept({ ...loading, state: 'error', message: 'Cannot read manifest' }), true);
  assert.equal(tracker.status(a).state, 'error');
  assert.equal(tracker.status(b).state, 'ready');
});

test('a source with no owner can join a project without restarting the process', () => {
  const tracker = new ServerStatusTracker();
  assert.equal(tracker.owner(a), undefined);
  tracker.assign(a, null);
  tracker.accept(loading);
  assert.equal(tracker.owner(a), null);
  assert.equal(tracker.deferAutomaticFeatures(a), true);
  assert.equal(tracker.status(a), undefined);
  tracker.assign(a, 'a');
  assert.equal(tracker.status(a), loading);
  tracker.forget(a);
  assert.equal(tracker.owner(a), undefined);
});

test('same-name declarations use the project encoded in their virtual URI', () => {
  const tracker = new ServerStatusTracker();
  tracker.accept(loading);
  tracker.accept(ready);
  assert.equal(tracker.status('folio-declaration:/a/Actor.psc'), loading);
  assert.equal(tracker.status('folio-declaration:/b/Actor.psc'), ready);
  assert.equal(declarationProject('folio-declaration:/../Actor.psc'), undefined);
  tracker.remove('a');
  assert.equal(tracker.status('folio-declaration:/a/Actor.psc'), undefined);
  assert.equal(tracker.status('folio-declaration:/b/Actor.psc'), ready);
});

test('reconnecting clears ownership and accepts a restarted generation', () => {
  const tracker = new ServerStatusTracker();
  tracker.assign(a, 'a');
  tracker.accept(loading);
  tracker.reset();
  assert.equal(tracker.owner(a), undefined);
  assert.equal(tracker.accept({ ...loading, generation: 0 }), true);
});

test('malformed progress does not corrupt the current status', () => {
  const tracker = new ServerStatusTracker();
  tracker.assign(a, 'a');
  tracker.accept(loading);
  for (const invalid of [null, {}, { ...loading, project: '' }, { ...loading, generation: -1 },
    { ...loading, state: 'connected' }, { ...loading, total: '40' }, { ...loading, completed: -1 }]) {
    assert.equal(tracker.accept(invalid), false);
  }
  assert.equal(tracker.status(a), loading);
});
