import test from 'node:test';
import assert from 'node:assert/strict';
import { boardChecks, demoProject, netlist, pcbPad, readProject, deleteComponent } from '../src/model.js';
import { parseValue, simulate, spice, waveformCsv } from '../src/simulate.js';
import { bom, kicadBoard, checkForFabrication } from '../src/export.js';

function near(actual, expected, tolerance = 1e-8) {
  assert.ok(Math.abs(actual - expected) < tolerance, actual + ' differs from ' + expected);
}

test('the example produces three named nets and has a fully routed PCB', () => {
  const project = readProject(JSON.parse(JSON.stringify(demoProject())));
  const circuit = netlist(project);
  assert.deepEqual(circuit.nets.map(n => n.name), ['IN', 'GND', 'OUT']);
  assert.equal(circuit.byPin.get('V1:2'), circuit.byPin.get('J2:2'));
  assert.deepEqual(pcbPad(project.components.find(c => c.id === 'C1'), 1), { x: 32.54, y: 20.73 });
  assert.deepEqual(boardChecks(project, circuit).issues, []);
  assert.doesNotThrow(() => checkForFabrication(project));
});

test('nets follow explicit endpoints, even when symbols overlap', () => {
  const project = demoProject();
  project.components[1].x = project.components[2].x;
  project.components[1].y = project.components[2].y;
  const circuit = netlist(project);
  assert.notEqual(circuit.byPin.get('R1:1'), circuit.byPin.get('C1:1'));
});

test('removing a wire invalidates a stale route and blocks export', () => {
  const project = demoProject();
  project.wires.splice(2, 1);
  assert.match(boardChecks(project, netlist(project)).issues.map(i => i.text).join('\n'), /no longer connects/);
  assert.throws(() => kicadBoard(project), /invalid trace/);
  assert.throws(() => checkForFabrication(project), /no longer connects/);
});

test('deleting a footprint removes only its schematic and board references', () => {
  const project = demoProject();
  project.vias.push({ id: '@V1', anchor: 'J1:1', x: 12, y: 13 });
  project.traces.push({ a: '@V1', b: 'R1:1', width: .4, layer: 'F.Cu', points: [] });
  deleteComponent(project, 'J1');
  assert.equal(project.vias.length, 0);
  assert.ok(project.traces.length > 0);
  assert.ok(project.traces.every(t => !t.a.startsWith('J1:') && !t.b.startsWith('J1:') && t.a !== '@V1'));
  assert.doesNotThrow(() => readProject(project));
});

test('board DRC detects open nets, copper collisions, and track width violations', () => {
  const project = demoProject();
  project.traces.pop();
  project.traces[0].width = .10;
  project.components.find(c => c.id === 'J2').bx = 10;
  const issues = boardChecks(project, netlist(project)).issues.map(i => i.text).join('\n');
  assert.match(issues, /unrouted/);
  assert.match(issues, /Copper clearance/);
  assert.match(issues, /minimum track width/);
});

test('a plated via links same-net routes across copper layers', () => {
  const project = demoProject();
  project.traces.shift();
  project.vias.push({ id: '@V1', anchor: 'J1:1', x: 14, y: 13 });
  project.traces.push(
    { a: 'J1:1', b: '@V1', layer: 'F.Cu', width: .4, points: [] },
    { a: '@V1', b: 'R1:1', layer: 'B.Cu', width: .4, points: [] },
  );
  assert.equal(boardChecks(project, netlist(project)).unrouted.length, 0);
  assert.match(kicadBoard(project), /\(via \(at 14 13\)/);
});

test('linear simulation agrees with the analytic RC transfer at cutoff', () => {
  const project = demoProject();
  const cutoff = 1 / (2 * Math.PI * 1000 * 100e-9);
  const result = simulate(project, { mode: 'ac', low: cutoff, high: cutoff * 10, steps: 10 });
  const output = result.series.find(series => series.name === 'OUT');
  near(output.values[0], 5 / Math.sqrt(2));
  near(output.phase[0], -45);
  assert.match(waveformCsv(result), /OUT phase \(deg\)/);
  const transient = simulate(project, { mode: 'tran', duration: .001, steps: 1000 });
  const voltage = transient.series.find(series => series.name === 'OUT').values;
  near(voltage[99], 0);
  assert.ok(voltage[199] > 3.1 && voltage[199] < 3.2);
  assert.ok(voltage[949] < .2);
  assert.deepEqual(simulate(project, { mode: 'op' }).series.map(s => s.values[0]), [0, 0]);
});

test('DC voltage and current sources stamp consistently in the solver and deck', () => {
  const project = demoProject();
  project.components[0].kind = 'V';
  const result = simulate(project, { mode: 'op' });
  near(result.series.find(s => s.name === 'OUT').values[0], 5);
  project.components[0].kind = 'I';
  project.components[0].value = '1m';
  project.wires.push({ a: 'N2:1', b: 'N3:1', name: '', points: [] });
  project.components = project.components.filter(c => c.kind !== 'C');
  project.wires = project.wires.filter(w => !w.a.startsWith('C1:') && !w.b.startsWith('C1:'));
  const driven = simulate(project, { mode: 'op' });
  near(driven.series.find(s => s.name === 'IN').values[0], -1);
  assert.match(spice(project), /0.001 AC 0.001/);
});

test('import and model parsing reject broken data', () => {
  const project = demoProject();
  project.traces[0].a = 'J300:1';
  assert.throws(() => readProject(project), /trace is malformed/);
  project.vias.push(null);
  assert.throws(() => readProject(project), /via is malformed/);
  assert.throws(() => parseValue('10evil'), /SPICE suffix/);
  near(parseValue('2.2µ'), 2.2e-6);
  near(parseValue('1MEG'), 1e6);
});

test('user text is quoted in interchange exports and inert in spreadsheet cells', () => {
  const project = demoProject();
  project.components[1].value = '=1+2';
  project.wires[2].name = 'A "label"';
  assert.ok(kicadBoard(project).includes('A \\"label\\"'));
  assert.ok(bom(project).includes("'=1+2"));
});
