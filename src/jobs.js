import { boardChecks, clone, csvCell, netlist, partOf, readProject, schPin } from './model.js';
import { bom, checkForFabrication, kicadBoard } from './export.js';
import { simulate, spice, waveformCsv } from './simulate.js';
import { drawBoard, drawSchematic } from './draw.js';

export const jobOutputs = {
  project: 'project.copperlab.json', netlist: 'nets.json', checks: 'checks.json',
  bom: 'bom.csv', placement: 'placement.csv', spice: 'circuit.cir', pcb: 'board.kicad_pcb',
  waveforms: 'waveforms.csv', schematic_svg: 'schematic.svg', board_svg: 'board.svg', gerbers: 'fabrication',
};

export const jobProfiles = {
  review: { name: 'review', gate: 'report', outputs: ['project', 'netlist', 'checks', 'schematic_svg', 'board_svg', 'bom'] },
  simulation: { name: 'simulation', gate: 'report', outputs: ['spice', 'waveforms'], simulation: { mode: 'tran' } },
  assembly: { name: 'assembly', gate: 'errors', outputs: ['bom', 'placement', 'board_svg'] },
  fabrication: { name: 'fabrication', gate: 'errors', outputs: ['checks', 'pcb', 'gerbers'] },
  release: { name: 'release', gate: 'errors', outputs: ['project', 'netlist', 'checks', 'bom', 'placement', 'schematic_svg', 'board_svg', 'pcb', 'gerbers'] },
};

const jsonOutput = value => JSON.stringify(value, null, 2) + '\n';
const slug = /^[a-z0-9][a-z0-9_-]{0,63}$/;
const simulationKeys = new Set(['mode', 'duration', 'steps', 'low', 'high']);
const plain = value => value && typeof value === 'object' && !Array.isArray(value);

export function jobSpec(input) {
  if (typeof input === 'string' && Object.hasOwn(jobProfiles, input)) return clone(jobProfiles[input]);
  if (!plain(input) || Object.keys(input).some(k => !['name', 'gate', 'outputs', 'simulation', 'variants'].includes(k))) {
    throw new Error('Choose a built-in profile or provide an output job object.');
  }
  const { name, gate = 'report', outputs, simulation, variants } = input;
  if (typeof name !== 'string' || !slug.test(name) || !['report', 'errors', 'warnings'].includes(gate)
    || !Array.isArray(outputs) || !outputs.length || new Set(outputs).size !== outputs.length
    || outputs.some(output => typeof output !== 'string' || !Object.hasOwn(jobOutputs, output))) throw new Error('Invalid job name, gate, or outputs.');
  if (simulation !== undefined && (!plain(simulation) || Object.entries(simulation).some(([key, val]) =>
    !simulationKeys.has(key) || (key === 'mode' ? !['op', 'tran', 'ac'].includes(val) : !Number.isFinite(val))))) {
    throw new Error('Invalid job simulation settings.');
  }
  if (variants !== undefined && (!Array.isArray(variants) || !variants.length || variants.length > 12)) {
    throw new Error('Provide 1–12 variants when variants are specified.');
  }
  const seen = new Set();
  for (const variant of variants ?? []) {
    if (!plain(variant) || Object.keys(variant).some(k => !['name', 'values', 'dnp'].includes(k))
      || typeof variant.name !== 'string' || !slug.test(variant.name) || seen.has(variant.name)) throw new Error('Each variant needs a unique lowercase name.');
    seen.add(variant.name);
    if (variant.values !== undefined && (!plain(variant.values) || Object.keys(variant.values).length > 200
      || Object.values(variant.values).some(value => typeof value !== 'string'))) throw new Error('Variant values must map references to strings.');
    if (variant.dnp !== undefined && (!Array.isArray(variant.dnp) || variant.dnp.length > 200
      || new Set(variant.dnp).size !== variant.dnp.length || variant.dnp.some(value => typeof value !== 'string'))) {
      throw new Error('Variant DNP must list unique component references.');
    }
  }
  return clone({ name, gate, outputs, simulation, variants });
}

export function designChecks(p) {
  const circuit = netlist(p);
  const board = boardChecks(p, circuit);
  const electrical = circuit.issues;
  const pcb = board.issues;
  const all = electrical.concat(pcb);
  return { electrical, pcb, unrouted: board.unrouted.map(item => ({ a: item.a, b: item.b, net: item.net.name })),
    errors: all.filter(issue => issue.level === 'error').length, warnings: all.filter(issue => issue.level === 'warn').length };
}

export function designNets(p) {
  return netlist(p).nets.map(({ name, node, pins, labels }) => ({ name, node, pins, labels }));
}

function resolveVariants(source, job) {
  const base = job.variants ?? [{ name: null }];
  return base.map(variant => {
    const p = clone(source);
    const index = new Map(p.components.map(c => [c.id, c]));
    for (const [id, value] of Object.entries(variant.values ?? {})) {
      if (!index.has(id)) throw new Error('Unknown variant reference ' + id + '.');
      index.get(id).value = value;
    }
    const dnp = new Set(variant.dnp ?? []);
    for (const id of dnp) {
      if (!index.has(id) || !partOf(index.get(id)).footprint) throw new Error('DNP requires a physical footprint: ' + id + '.');
    }
    return { name: variant.name, p: readProject(p), dnp };
  });
}

export function planJob(source, input) {
  const job = jobSpec(input);
  const checks = designChecks(source);
  const warningsGate = job.gate === 'warnings' && checks.warnings > 0;
  const errorGate = job.gate !== 'report' && checks.errors > 0;
  const needsKiCad = job.outputs.includes('gerbers');
  let fabricationBlock = null;
  if (needsKiCad) {
    try { checkForFabrication(source); }
    catch (error) { fabricationBlock = error.message; }
  }
  const variants = resolveVariants(source, job).map(({ name, dnp }) => ({
    name, dnp: [...dnp], outputs: job.outputs.map(output => (name ? 'variants/' + name + '/' : '') + jobOutputs[output]),
  }));
  return { job, checks, needsKiCad, ready: !warningsGate && !errorGate && !fabricationBlock, fabricationBlock, variants };
}

function placement(p, dnp) {
  const rows = [['Reference', 'Value', 'X (mm, right)', 'Y (mm, down)', 'Rotation (degrees, clockwise)', 'Side', 'Populate']];
  for (const c of p.components.filter(item => partOf(item).footprint)) {
    rows.push([c.id, c.value, c.bx, c.by, c.boardAngle, 'Front', dnp.has(c.id) ? 'No' : 'Yes']);
  }
  return rows.map(row => row.map(value => typeof value === 'number' ? String(value) : csvCell(value)).join(',')).join('\r\n') + '\r\n';
}

function drawing(p, board) {
  const circuit = netlist(p);
  const view = { visible: { 'F.Cu': true, 'B.Cu': true }, layer: 'F.Cu', rats: true };
  const points = p.components.flatMap(c => [schPin(c, 1), schPin(c, partOf(c).pins)])
    .concat(p.wires.flatMap(w => w.points));
  const left = Math.min(0, ...points.map(p => p.x - 50)), right = Math.max(800, ...points.map(p => p.x + 100));
  const top = Math.min(0, ...points.map(p => p.y - 50)), bottom = Math.max(500, ...points.map(p => p.y + 50));
  const box = board ? { x: -6, y: -6, w: p.width + 12, h: p.height + 12 }
    : { x: left, y: top, w: right - left, h: bottom - top };
  const body = board ? drawBoard(p, view, circuit, boardChecks(p, circuit), box) : drawSchematic(p, view, circuit, box);
  return '<svg xmlns="http://www.w3.org/2000/svg" viewBox="' + [box.x, box.y, box.w, box.h].join(' ')
    + '"><rect x="' + box.x + '" y="' + box.y + '" width="' + box.w + '" height="' + box.h
    + '" fill="#111b25"/><g font-family="monospace">' + body + '</g></svg>\n';
}

function populateForSimulation(p, dnp) {
  const circuit = clone(p);
  // Preserve connectivity through DNP pad junctions while removing the modeled devices.
  circuit.components = circuit.components.flatMap(component => {
    if (!dnp.has(component.id)) return [component];
    const [a, b] = [1, 2].map(pin => {
      const id = component.id + '_dnp' + pin;
      const point = schPin(component, pin);
      for (const wire of circuit.wires) {
        if (wire.a === component.id + ':' + pin) wire.a = id + ':1';
        if (wire.b === component.id + ':' + pin) wire.b = id + ':1';
      }
      return { ...component, ...point, id, kind: 'N', value: '' };
    });
    return [a, b];
  });
  return circuit;
}

export function makeJobFiles(source, input) {
  const plan = planJob(source, input);
  if (!plan.ready) throw new Error('Output job blocked by design checks. ' + (plan.fabricationBlock ?? (plan.checks.errors + ' errors and ' + plan.checks.warnings + ' warnings.')));
  const files = {};
  const fabrication = [];
  const { job } = plan;
  for (const { name, p, dnp } of resolveVariants(source, job)) {
    const prefix = name ? 'variants/' + name + '/' : '';
    const getSimulationProject = () => populateForSimulation(p, dnp);
    const generators = {
      project: () => jsonOutput(p), netlist: () => jsonOutput(designNets(p)), checks: () => jsonOutput(plan.checks),
      bom: () => bom({ ...p, components: p.components.filter(c => !dnp.has(c.id)) }),
      placement: () => placement(p, dnp), spice: () => spice(getSimulationProject()),
      pcb: () => kicadBoard(p), waveforms: () => waveformCsv(simulate(getSimulationProject(), job.simulation)),
      schematic_svg: () => drawing(p, false), board_svg: () => drawing(p, true),
    };
    for (const output of job.outputs) {
      const path = prefix + jobOutputs[output];
      if (output === 'gerbers') fabrication.push({ path, project: p, dnp });
      else files[path] = generators[output]();
    }
  }
  return { plan, files, fabrication };
}
