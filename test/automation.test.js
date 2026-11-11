import test from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtemp, readFile, readdir, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { demoProject, emptyProject } from '../src/model.js';
import { applyEdits, describeChanges } from '../src/edits.js';
import { makeJobFiles, planJob } from '../src/jobs.js';
import { runOutputJob, sha256 } from '../src/node/output.js';
import { ProjectStore } from '../src/node/store.js';

async function directory(t) {
  const root = await mkdtemp(join(tmpdir(), 'copperlab-test-'));
  t.after(() => rm(root, { recursive: true, force: true }));
  return root;
}

test('an edit batch spans schematic and board and a failed batch leaves its input intact', () => {
  const source = demoProject();
  const result = applyEdits(source, [
    { op: 'component_set', id: 'R1', value: '2k', angle: 180, bx: 24 },
    { op: 'wire_set', index: 2, name: 'V_IN' },
    { op: 'track_delete', index: 0 },
    { op: 'via_add', anchor: 'J1:1', x: 14, y: 13 },
    { op: 'track_add', a: 'J1:1', b: '@V1', layer: 'F.Cu', width: .4 },
    { op: 'track_add', a: '@V1', b: 'R1:1', layer: 'B.Cu', width: .4 },
  ]);
  assert.deepEqual(describeChanges(source, result.project).components.modified, ['R1']);
  assert.deepEqual(describeChanges(source, result.project).vias.added, ['@V1']);
  assert.equal(result.results[3].id, '@V1');
  assert.throws(() => applyEdits(source, [
    { op: 'component_set', id: 'R1', value: '2k' },
    { op: 'track_add', a: 'R1:1', b: 'R1:2', layer: 'F.Cu', width: .3 },
  ]), /same schematic net/);
  assert.equal(source.components.find(c => c.id === 'R1').value, '1k');
  assert.equal(source.vias.length, 0);
});

test('output jobs apply assembly variants without changing their source project', () => {
  const source = demoProject();
  const job = { name: 'assembly-release', outputs: ['bom', 'placement', 'spice', 'board_svg', 'schematic_svg'],
    variants: [{ name: 'standard' }, { name: 'alternate', values: { R1: '2k' }, dnp: ['C1'] }] };
  const { plan, files } = makeJobFiles(source, job);
  assert.equal(plan.variants.length, 2);
  assert.match(files['variants/standard/bom.csv'], /"C1","100n"/);
  assert.doesNotMatch(files['variants/alternate/bom.csv'], /"C1"/);
  assert.match(files['variants/alternate/placement.csv'], /"C1".+"No"/);
  assert.match(files['variants/alternate/circuit.cir'], /RR1 .+ 2000/);
  assert.doesNotMatch(files['variants/alternate/circuit.cir'], /^CC1/m);
  assert.match(files['variants/alternate/schematic.svg'], /^<svg/);
  assert.equal(source.components.find(c => c.id === 'R1').value, '1k');
});

test('gates block bad releases and reject unsafe variant names', async t => {
  const root = await directory(t);
  const project = demoProject();
  project.traces.pop();
  assert.equal(planJob(project, 'release').ready, false);
  await assert.rejects(runOutputJob(project, 'release', join(root, 'invalid')), /blocked/);
  assert.deepEqual(await readdir(root), []);
  assert.throws(() => planJob(project, { name: 'bad', outputs: ['bom'], variants: [{ name: '../escape' }] }), /lowercase name/);
  assert.equal(planJob(emptyProject(), { name: 'warn', gate: 'warnings', outputs: ['bom'] }).ready, false);
  assert.equal(planJob(emptyProject(), 'review').ready, true);
});

test('revision commits use compare-and-swap across independent store instances', async t => {
  const root = await directory(t);
  const one = new ProjectStore(root);
  const two = new ProjectStore(root);
  const initial = await one.create(demoProject(), 'initial');
  const { projectId } = initial;
  const results = await Promise.allSettled([
    one.commit(projectId, 1, { ...initial.project, title: 'One' }, 'first'),
    two.commit(projectId, 1, { ...initial.project, title: 'Two' }, 'second'),
  ]);
  assert.equal(results.filter(result => result.status === 'fulfilled').length, 1);
  assert.match(results.find(result => result.status === 'rejected').reason.message, /Revision conflict/);
  assert.deepEqual((await one.history(projectId)).map(r => r.revision), [2, 1]);
  assert.equal((await one.get(projectId, 1)).project.title, 'RC Pulse Filter');
});

test('release manifests identify the source revision and permit bounded artifact reads', async t => {
  const store = new ProjectStore(await directory(t));
  const initial = await store.create(demoProject(), 'initial');
  const { projectId } = initial;
  await store.commit(projectId, 1, { ...initial.project, title: 'New title' }, 'rename');
  const { releaseId, manifest } = await store.release(projectId, 1, 'review');
  assert.equal(manifest.source.revision, 1);
  assert.equal(manifest.project, 'RC Pulse Filter');
  assert.equal(manifest.sourceSha256, sha256(JSON.stringify(initial.project)));
  const chunks = [];
  let offset = 0;
  while (offset !== null) {
    const result = await store.artifact(projectId, releaseId, 'bom.csv', offset, 17);
    chunks.push(Buffer.from(result.data, 'base64'));
    offset = result.nextOffset;
  }
  assert.equal(sha256(Buffer.concat(chunks)), manifest.artifacts.find(file => file.path === 'bom.csv').sha256);
  await assert.rejects(store.artifact(projectId, releaseId, '../../revisions/1.json'), /Artifact not found/);
});

test('KiCad-backed job generates checked Gerber and Excellon artifacts when KiCad is installed', async t => {
  try { execFileSync(process.env.KICAD_CLI || 'kicad-cli', ['version']); }
  catch { return t.skip('KiCad CLI unavailable'); }
  const root = await directory(t);
  const destination = join(root, 'fab');
  const manifest = await runOutputJob(demoProject(), 'release', destination);
  const report = JSON.parse(await readFile(join(destination, 'fabrication/drc.json'), 'utf8'));
  assert.deepEqual(report.violations, []);
  assert.deepEqual(report.unconnected_items, []);
  assert.ok(manifest.artifacts.some(item => /gerbers\/.*Edge_Cuts/.test(item.path)));
  assert.ok(manifest.artifacts.some(item => /drill\/.*-PTH\.drl/.test(item.path)));
  await assert.rejects(runOutputJob(demoProject(), 'release', destination), /already exists/);
});

test('bulk parameters propagate into the BOM and can be removed', () => {
  const source = demoProject();
  const { project } = applyEdits(source, [
    { op: 'component_bulk_set', kind: 'J', parameters: { MPN: 'Example-2P', Vendor: 'Test' } },
    { op: 'component_set', id: 'J2', parameters: { Vendor: null } },
  ]);
  const { files } = makeJobFiles(project, { name: 'bom', outputs: ['bom'] });
  assert.match(files['bom.csv'], /Param: MPN.+Param: Vendor/);
  assert.match(files['bom.csv'], /"J2".+"Example-2P",""/);
  assert.equal(source.components.find(c => c.id === 'J1').parameters, undefined);
  assert.throws(() => applyEdits(source, [{ op: 'component_bulk_set', value: 'all' }]), /selector/);
});
