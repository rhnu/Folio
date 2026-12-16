const assert = require('node:assert/strict');
const path = require('node:path');
const { test } = require('node:test');
const { ManifestDiscovery } = require('../out/discovery.js');

const source = path.join('Skyrim', 'mods', 'Sample', 'src', 'papyrus');
const file = path.join(source, 'Editable.psc');
const manifest = path.join('Skyrim', 'mods', 'Sample', 'folio.toml');

test('a workspace boundary hides unrelated ancestor projects', async () => {
  const outer = path.join('Skyrim', 'folio.toml');
  const discovery = new ManifestDiscovery(async candidate => candidate === outer);
  assert.equal(await discovery.nearest(file, path.join('Skyrim', 'mods')), undefined);
  assert.equal(await discovery.nearest(file), outer);
});

test('manifest additions and removals change the nearest project of an already-open script', async () => {
  const outer = path.join('Skyrim', 'folio.toml');
  const manifests = new Set([outer]);
  const discovery = new ManifestDiscovery(async candidate => manifests.has(candidate));
  assert.equal(await discovery.nearest(file), outer);
  manifests.add(manifest);
  discovery.reset();
  assert.equal(await discovery.nearest(file), manifest);
  manifests.delete(manifest);
  discovery.reset();
  assert.equal(await discovery.nearest(file), outer);
});

test('siblings share pending probes and both positive and negative results', async () => {
  const probes = new Set();
  const discovery = new ManifestDiscovery(async candidate => {
    assert.ok(!probes.has(candidate), 'duplicate lookup for ' + candidate);
    probes.add(candidate);
    return candidate === manifest;
  });
  const sibling = path.join(source, 'Another.psc');
  assert.deepEqual(await Promise.all([discovery.nearest(file), discovery.nearest(sibling)]), [manifest, manifest]);
  assert.equal(await discovery.nearest(file), manifest);
});

test('I/O failures remain visible and do not become persistent misses', async () => {
  let unavailable = true;
  const error = new Error('permission denied');
  const discovery = new ManifestDiscovery(async candidate => {
    if (unavailable) { throw error; }
    return candidate === manifest;
  });
  await assert.rejects(discovery.nearest(file), error);
  unavailable = false;
  assert.equal(await discovery.nearest(file), manifest);
});

test('a loose file can gain a project while its directory is no longer watched', async () => {
  const manifests = new Set();
  const discovery = new ManifestDiscovery(async candidate => manifests.has(candidate));
  assert.equal(await discovery.nearest(file), undefined);
  discovery.unwatch(path.dirname(manifest));
  manifests.add(manifest);
  assert.equal(await discovery.nearest(file), manifest);
});
