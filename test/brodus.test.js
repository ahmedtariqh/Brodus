import test from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { captureReuse, deviceEntry, insertReuse, makeDevice, readReusePack, reusePack } from '../src/reuse.js';
import { demoProject, emptyProject, netlist, pcbPad, readProject } from '../src/model.js';
import { kicadBoard } from '../src/export.js';
import { calculateCost } from '../src/cost.js';
import { coworkProposal, optimizeTrace, validateCoworkEdits } from '../src/cowork.js';
import { inspectKiCadLibrary } from '../src/kicad-library.js';
import { runImport } from '../src/node/integrations.js';
import { checkWithKiCad } from '../src/node/output.js';
import { mouserQuotes, priceBom } from '../src/node/prices.js';

const footprint = '(footprint "RoundDual" (pad "1" thru_hole circle (at 0 0) (size 1.7 1.7) (drill 0.85) (layers "*.Cu" "*.Mask"))'
  + ' (pad "2" thru_hole circle (at 0 2.54) (size 1.7 1.7) (drill 0.85) (layers "*.Cu" "*.Mask")))';
const quote = { mpn: 'RC-1', supplier: 'Test distributor', currency: 'USD', url: 'https://example.com/part',
  observedAt: '2026-06-01T00:00:00Z', minOrder: 1, multiple: 5, available: 30,
  breaks: [{ quantity: 1, price: '0.25' }, { quantity: 20, price: '0.1' }] };
const hasKiCad = () => {
  try { execFileSync(process.env.KICAD_CLI || 'kicad-cli', ['version']); return true; }
  catch { return false; }
};

test('module capture maps boundary pins and allocates new reference designators', () => {
  const project = demoProject();
  const module = captureReuse(project, { kind: 'module', name: 'Low-pass', ids: ['R1', 'C1'] });
  assert.deepEqual(module.ports.map(port => port.pin).sort(), ['C1:1', 'C1:2', 'R1:1', 'R1:2']);
  const one = insertReuse(emptyProject(), module);
  const two = insertReuse(one.project, module, { point: { x: 450, y: 450 }, copper: false });
  assert.deepEqual(one.refs.filter(ref => !ref.startsWith('N')), ['R1', 'C1']);
  assert.deepEqual(two.refs.filter(ref => !ref.startsWith('N')), ['R2', 'C2']);
  assert.equal(one.project.traces.length, 1);
  assert.ok(two.ports.every(port => port.pin.startsWith('R2:') || port.pin.startsWith('C2:')));
  assert.equal(two.project.modules.length, 2);
  assert.equal(netlist(two.project).byPin.get('C1:1').pins.includes('C2:1'), false);
  assert.equal(readReusePack(JSON.parse(JSON.stringify(reusePack([module]))))[0].name, 'Low-pass');
});

test('custom named devices have routable multi-pin pad geometry and native export', async t => {
  const entry = deviceEntry(makeDevice('Four pin driver', 'U', ['IN', 'GND', 'OUT', 'VCC']));
  const { project } = insertReuse(emptyProject(), entry);
  const device = project.components[0];
  assert.equal(netlist(project).nets.length, 4);
  assert.equal(device.device.pins[3].name, 'VCC');
  assert.notDeepEqual(pcbPad(device, 3), pcbPad(device, 4));
  assert.match(kicadBoard(project), /\(pad "4" thru_hole circle/);
  assert.doesNotThrow(() => readProject(JSON.parse(JSON.stringify(project))));
  if (hasKiCad()) {
    const report = await checkWithKiCad(project);
    assert.deepEqual(report.violations, []);
  }
});

test('KiCad library converts compatible pads and preserves unsupported symbols as indexed native data', () => {
  const result = inspectKiCadLibrary('RoundDual.kicad_mod', footprint);
  assert.equal(result.index[0].editable, true);
  assert.equal(result.entries[0].device.pins[1].pad.y, 2.54);
  const symbols = inspectKiCadLibrary('parts.kicad_sym', '(kicad_symbol_lib (symbol "Single" (property "Reference" "J")'
    + '(symbol "Single_1_1" (pin passive line (at -2 0 0) (name "SIGNAL") (number "1"))))'
    + '(symbol "Derived" (extends "Single")))');
  assert.equal(symbols.entries[0].device.pins[0].name, 'SIGNAL');
  assert.equal(symbols.index[1].editable, false);
});

test('BOM cost groups exact MPNs, honors order multiples, and keeps missing quotes out of totals', () => {
  const project = demoProject();
  for (const ref of ['R1', 'C1']) project.components.find(c => c.id === ref).parameters = { MPN: 'RC-1' };
  const cost = calculateCost(project, [quote], { boards: 5, dnp: ['J2'] });
  assert.equal(cost.subtotal, '2');
  assert.equal(cost.lines[0].required, 10);
  assert.equal(cost.lines[0].order, 20);
  assert.equal(cost.complete, false);
  assert.equal(cost.missing, 1);
  assert.equal(calculateCost(project, [quote], { currency: 'EUR' }).subtotal, '0');
  const mouser = mouserQuotes({ SearchResults: { Parts: [{ ManufacturerPartNumber: 'RC-1', ProductDetailUrl: quote.url,
    AvailabilityInStock: '20', PriceBreaks: [{ Quantity: 1, Price: '0,05 €', Currency: 'EUR' }] }] } },
  { mpn: 'RC-1', manufacturer: '' }, 'EUR', quote.observedAt);
  assert.equal(mouser[0].breaks[0].price, '0.05');
});

test('authorized agent pricing fallback transmits only unmatched part demand', async t => {
  let input;
  const server = createServer(async (req, res) => {
    const chunks = [];
    for await (const chunk of req) chunks.push(chunk);
    input = JSON.parse(Buffer.concat(chunks).toString());
    res.end(JSON.stringify({ quotes: [quote] }));
  });
  await new Promise((resolve, reject) => server.listen(0, '127.0.0.1', resolve).once('error', reject));
  t.after(() => new Promise(resolve => server.close(resolve)));
  const original = process.env.BRODUS_AGENT_QUOTES_URL;
  const supplierKey = process.env.BRODUS_MOUSER_KEY;
  process.env.BRODUS_AGENT_QUOTES_URL = 'http://127.0.0.1:' + server.address().port + '/prices';
  delete process.env.BRODUS_MOUSER_KEY;
  t.after(() => {
    if (original === undefined) delete process.env.BRODUS_AGENT_QUOTES_URL;
    else process.env.BRODUS_AGENT_QUOTES_URL = original;
    if (supplierKey !== undefined) process.env.BRODUS_MOUSER_KEY = supplierKey;
  });
  const project = demoProject();
  project.components.find(c => c.id === 'R1').parameters = { MPN: quote.mpn };
  await priceBom(project);
  assert.equal(input, undefined);
  const result = await priceBom(project, { allowAgent: true });
  assert.deepEqual(input, { currency: 'USD', parts: [{ mpn: 'RC-1', manufacturer: '', required: 1 }] });
  assert.equal(result.subtotal, '1.25');
});

test('two-layer routing inserts checked vias only within the configured budget', async () => {
  const project = demoProject();
  project.traces = [];
  project.rules = { keepouts: [{ x: 12, y: 0, width: .35, height: 36, layer: 'F.Cu' }, { x: 17, y: 0, width: .35, height: 36, layer: 'B.Cu' }] };
  const routes = [{ a: 'J1:1', b: 'R1:1' }];
  assert.equal(coworkProposal(project, { routes, maxVias: 0 }).operations.length, 0);
  const routed = coworkProposal(project, { routes, maxVias: 1 });
  assert.equal(routed.operations.filter(op => op.op === 'via_add').length, 1);
  assert.deepEqual(new Set(routed.operations.filter(op => op.op === 'track_add').map(op => op.layer)), new Set(['F.Cu', 'B.Cu']));
  assert.equal(validateCoworkEdits(project, routed.operations).after.vias.length, 1);
  const optimized = optimizeTrace(demoProject(), 0);
  assert.equal(optimized.optimized, true);
  assert.throws(() => validateCoworkEdits(demoProject(), optimized.operations), /Cowork may add/);
  assert.equal(validateCoworkEdits(demoProject(), optimized.operations, true).checks.errors, 0);
});

test('project archives preserve original bytes, expose editable data, and reject unsafe members', async t => {
  const python = process.env.BRODUS_PYTHON || 'python3';
  try { execFileSync(python, ['--version']); } catch { return t.skip('Python unavailable'); }
  const root = await mkdtemp(join(tmpdir(), 'brodus-test-'));
  t.after(() => rm(root, { recursive: true, force: true }));
  const src = join(root, 'src');
  await mkdir(src);
  await writeFile(join(src, 'Example.kicad_pcb'), kicadBoard(demoProject()));
  await writeFile(join(src, 'Example.kicad_pro'), '{}');
  await writeFile(join(src, 'project.copperlab.json'), JSON.stringify(demoProject()));
  await writeFile(join(src, 'RoundDual.kicad_mod'), footprint);
  const zip = join(root, 'design.zip');
  execFileSync(python, ['-c', 'import pathlib,sys,zipfile; root=pathlib.Path(sys.argv[1]); z=zipfile.ZipFile(sys.argv[2],"w"); [z.write(p,"design/"+p.name) for p in root.iterdir()]; z.close()', src, zip]);
  const bytes = await readFile(zip);
  const out = join(root, 'import');
  const imported = await runImport('design.zip', bytes, out);
  assert.equal(imported.members.length, 4);
  assert.equal(imported.libraryEntries.length, 1);
  assert.ok(imported.artifacts.some(file => file.name === 'editable-project.json'));
  assert.deepEqual(await readFile(join(out, 'original.zip')), bytes);
  if (hasKiCad()) assert.ok(imported.artifacts.some(file => file.name === 'board-1-drc.json'));
  const bad = join(root, 'bad.zip');
  execFileSync(python, ['-c', 'import sys,zipfile; z=zipfile.ZipFile(sys.argv[1],"w"); z.writestr("../escape","x"); z.close()', bad]);
  await assert.rejects(runImport('bad.zip', await readFile(bad), join(root, 'bad')), /Unsafe or duplicate archive path/);
});
