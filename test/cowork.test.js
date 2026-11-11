import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { execFileSync } from 'node:child_process';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { demoProject, emptyProject, netlist, readProject } from '../src/model.js';
import { coworkProposal, friendlyAlerts, validateCoworkEdits } from '../src/cowork.js';
import { kicadBoard } from '../src/export.js';
import { detectImport, importEditable } from '../src/import.js';
import { simulate, spice } from '../src/simulate.js';
import { askCowork } from '../src/node/llm.js';
import { readIntegrationArtifact, runImport } from '../src/node/integrations.js';

test('routing observes project keepouts, net width, and layer with a deterministic result', () => {
  const project = demoProject();
  project.traces = [];
  project.rules = { nets: [{ name: 'IN', minWidth: .55, layer: 'B.Cu' }], keepouts: [{ x: 13, y: 11.5, width: 3, height: 3 }] };
  readProject(project);
  const a = coworkProposal(project, { route: true });
  const b = coworkProposal(project, { route: true });
  assert.deepEqual(a.operations, b.operations);
  assert.equal(a.operations.length, 5);
  assert.equal(a.unrouted, 0);
  assert.equal(a.checks.errors, 0);
  const input = a.operations.find(trace => [trace.a, trace.b].includes('R1:1'));
  assert.equal(input.layer, 'B.Cu');
  assert.equal(input.width, .55);
  assert.ok(input.points.length > 0);
  assert.equal(project.traces.length, 0);
  assert.throws(() => validateCoworkEdits(project, [{ ...input, points: [] }]), /keepout/);
});

test('cowork blocks net merges, overlapping symbols, and direct LLM tracks', () => {
  const project = demoProject();
  assert.throws(() => coworkProposal(project, { operations: [{ op: 'wire_add', a: 'R1:1', b: 'C1:1' }] }), /merge existing/);
  assert.throws(() => coworkProposal(project, { operations: [{ op: 'component_add', kind: 'G', x: 360, y: 150 }] }), /overlaps/);
  assert.throws(() => coworkProposal(project, { operations: [{ op: 'track_add', a: 'R1:1', b: 'J1:1' }] }), /use the router/);
});

test('friendly alert settings do not bypass hard routing checks', () => {
  const project = demoProject();
  project.traces[0].width = .1;
  assert.ok(friendlyAlerts(project).some(alert => alert.category === 'layout'));
  assert.ok(!friendlyAlerts(project, { layout: false }).some(alert => alert.category === 'layout'));
  assert.throws(() => validateCoworkEdits(demoProject(), [{ op: 'track_add', a: 'R1:1', b: 'J1:1', layer: 'F.Cu', width: .1 }]), /minimum track width/);
});

test('SPICE auto-import restores the routed example circuit graph and preserves analytic output', () => {
  const p = demoProject();
  const imported = importEditable('test.cir', spice(p));
  assert.equal(imported.format, 'spice');
  assert.equal(netlist(imported.project).nets.length, 3);
  const options = { mode: 'ac', steps: 20 };
  const original = simulate(p, options).series.find(curve => curve.name === 'OUT');
  const restored = simulate(imported.project, options).series.find(curve => curve.name === 'OUT');
  assert.deepEqual(original, restored);
  assert.throws(() => importEditable('bad.cir', 'Title\n.include /etc/passwd\n.end'), /Unsupported/);
  assert.equal(detectImport('OldBoard.PcbDoc'), 'altium-board');
  assert.equal(detectImport('OldBoard.brd', '<eagle version="9">'), 'eagle-board');
});

test('the model provider proposes a real sketch with an explicit sharing gate', async t => {
  let received;
  let modelPlan = { summary: 'RC sketch', operations: [
    { op: 'component_add', kind: 'V', x: 100, y: 160, value: '5' },
    { op: 'component_add', kind: 'R', x: 245, y: 150, bx: 18, by: 10 },
    { op: 'component_add', kind: 'C', x: 400, y: 225, angle: 90, bx: 32, by: 22 },
    { op: 'component_add', kind: 'G', x: 270, y: 335 },
    { op: 'wire_add', a: 'V1:1', b: 'R1:1', name: 'IN' },
    { op: 'wire_add', a: 'R1:2', b: 'C1:1', name: 'OUT' },
    { op: 'wire_add', a: 'V1:2', b: 'G1:1' },
    { op: 'wire_add', a: 'C1:2', b: 'G1:1' },
  ], route: true };
  const server = createServer(async (request, response) => {
    const chunks = [];
    for await (const chunk of request) chunks.push(chunk);
    received = JSON.parse(Buffer.concat(chunks));
    response.end(JSON.stringify({ choices: [{ message: { content: JSON.stringify(modelPlan) } }] }));
  });
  await new Promise((resolve, reject) => server.listen(0, '127.0.0.1', resolve).once('error', reject));
  t.after(() => new Promise(resolve => server.close(resolve)));
  const prior = { url: process.env.COPPERLAB_LLM_URL, model: process.env.COPPERLAB_LLM_MODEL };
  process.env.COPPERLAB_LLM_URL = 'http://127.0.0.1:' + server.address().port + '/v1';
  process.env.COPPERLAB_LLM_MODEL = 'fixture';
  t.after(() => {
    if (prior.url === undefined) delete process.env.COPPERLAB_LLM_URL;
    else process.env.COPPERLAB_LLM_URL = prior.url;
    if (prior.model === undefined) delete process.env.COPPERLAB_LLM_MODEL;
    else process.env.COPPERLAB_LLM_MODEL = prior.model;
  });
  const project = { ...emptyProject(), title: 'not sent' };
  await assert.rejects(askCowork(project, 'Draw a filter', false), /Confirm sharing/);
  assert.equal(received, undefined);
  const status = [];
  const draft = await askCowork(project, 'Draw a filter', true, undefined, event => status.push(event));
  assert.equal(draft.summary, 'RC sketch');
  assert.equal(draft.operations.length, 9);
  assert.equal(draft.unrouted, 0);
  assert.equal(project.components.length, 0);
  assert.equal(received.model, 'fixture');
  assert.equal(status.length, 2);
  assert.ok(!received.messages[1].content.includes('not sent'));
  modelPlan = { summary: 'Unsafe', operations: [{ op: 'wire_add', a: 'R1:1', b: 'R1:2' }] };
  await assert.rejects(askCowork(demoProject(), 'connect it', true), /merge existing/);
});

test('native KiCad import retains bytes and generates DRC and interchange outputs', async t => {
  try { execFileSync(process.env.KICAD_CLI || 'kicad-cli', ['version']); }
  catch { return t.skip('KiCad CLI unavailable'); }
  const root = await mkdtemp(join(tmpdir(), 'copperlab-import-test-'));
  t.after(() => rm(root, { recursive: true, force: true }));
  const id = '11111111-2222-3333-4444-555555555555';
  const board = Buffer.from(kicadBoard(demoProject()));
  const report = await runImport('example.kicad_pcb', board, join(root, id));
  assert.equal(report.findings, 0);
  for (const name of ['board.step', 'ipc2581.xml', 'preview.svg']) assert.ok(report.artifacts.some(file => file.name === name));
  assert.deepEqual(await readFile(join(root, id, 'design.kicad_pcb')), board);
  const fragment = await readIntegrationArtifact(root, id, 'design.kicad_pcb', 0, 13);
  assert.deepEqual(Buffer.from(fragment.data, 'base64'), board.subarray(0, 13));
  await assert.rejects(readIntegrationArtifact(root, id, '../manifest.json'), /Invalid/);
});
