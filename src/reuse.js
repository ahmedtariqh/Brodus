import { addComponent, boardChecks, clone, emptyProject, netlist, padSpec, partOf, pcbPad, pinKey, pinNumbers, readDevice, readProject, refPin, traceNet } from './model.js';

const reuseKinds = ['snippet', 'module', 'device'];
const validName = name => typeof name === 'string' && name.trim() && name.length <= 80 && !/[\u0000-\u001f\u007f]/.test(name);
const makeKey = () => globalThis.crypto?.randomUUID?.() ?? 'entry-' + Date.now() + '-' + Math.random().toString(36).slice(2);
const entryKey = /^[a-z0-9-]{1,64}$/;
const movedPoint = (p, dx, dy) => ({ x: p.x + dx, y: p.y + dy });
const uniq = items => [...new Set(items)];

export function makeDevice(name, prefix, pinNames, footprint = 'dip', spacing = 2.54, rowGap = 7.62) {
  if (!Array.isArray(pinNames) || !pinNames.length || pinNames.length > 32 || !['dip', 'header', 'symbol'].includes(footprint)
    || !Number.isFinite(spacing) || !Number.isFinite(rowGap) || spacing <= 0 || rowGap <= 0) throw new Error('Enter up to 32 pin names and positive dimensions.');
  const leftCount = Math.ceil(pinNames.length / 2);
  const pins = pinNames.map((name, i) => {
    const left = i < leftCount;
    const y = footprint === 'header' ? (i - (pinNames.length - 1) / 2) * spacing
      : ((left ? i : pinNames.length - 1 - i) - (leftCount - 1) / 2) * spacing;
    const pin = { name, side: left ? 'left' : 'right' };
    if (footprint !== 'symbol') pin.pad = { x: footprint === 'header' ? 0 : (left ? -.5 : .5) * rowGap, y,
      diameter: Math.min(1.7, spacing * .8, rowGap * .8), drill: Math.min(.85, spacing * .4, rowGap * .4) };
    return pin;
  });
  return readDevice({ name, prefix: prefix.toUpperCase(), pins });
}

export function deviceEntry(device) {
  const data = readDevice(device);
  return { id: makeKey(), kind: 'device', name: data.name, device: data };
}

export function captureReuse(project, { kind, name, ids, copper = true }) {
  if (!['snippet', 'module'].includes(kind) || !validName(name) || !Array.isArray(ids) || !ids.length) {
    throw new Error('Name the reusable block and select one or more components.');
  }
  const requested = new Set(ids);
  const chosen = project.components.filter(c => requested.has(c.id));
  if (chosen.length !== requested.size) throw new Error('A selected component no longer exists.');
  const original = netlist(project);
  const count = new Map();
  const pins = chosen.flatMap(c => pinNumbers(c).map(pin => pinKey(c.id, pin)));
  for (const pin of pins) {
    const net = original.byPin.get(pin);
    count.set(net, (count.get(net) ?? 0) + 1);
  }
  const selected = new Set([...requested, ...project.components.filter(c => c.kind === 'N'
    && (count.get(original.byPin.get(c.id + ':1')) ?? 0) > 1).map(c => c.id)]);
  const owns = key => selected.has(refPin(key)[0]);
  const components = project.components.filter(c => selected.has(c.id));
  const wires = project.wires.filter(w => owns(w.a) && owns(w.b));
  const vias = copper ? project.vias.filter(via => owns(via.anchor)) : [];
  const viaIds = new Set(vias.map(via => via.id));
  const boardOwns = key => key.startsWith('@') ? viaIds.has(key) : owns(key);
  const draft = { ...emptyProject(), title: name.trim(), components, wires, vias };
  const localCircuit = netlist(draft);
  const traces = copper ? project.traces.filter(t => boardOwns(t.a) && boardOwns(t.b) && traceNet(draft, localCircuit, t)) : [];
  const keptVias = vias.filter(via => traces.some(trace => trace.a === via.id || trace.b === via.id));
  const ports = kind === 'module' ? pins.filter(pin => {
    const net = original.byPin.get(pin);
    return net.pins.length === 1 || net.pins.some(key => !owns(key));
  }).map(pin => ({ pin, name: original.byPin.get(pin).labels[0] || (original.byPin.get(pin).name === 'GND' ? 'GND' : pin) })) : [];
  const design = readProject(clone({ ...draft, traces, vias: keptVias }));
  return { id: makeKey(), kind, name: name.trim(), design, ports };
}

export function readReuseEntry(entry) {
  if (!entry || !entryKey.test(entry.id) || !reuseKinds.includes(entry.kind) || !validName(entry.name)) throw new Error('A library entry is malformed.');
  const { id, kind, name } = entry;
  if (kind === 'device') return { id, kind, name, device: readDevice(entry.device) };
  const design = readProject(entry.design);
  const allPins = new Set(design.components.flatMap(c => pinNumbers(c).map(pin => pinKey(c.id, pin))));
  if (!design.components.length || !Array.isArray(entry.ports) || entry.ports.length > 256
    || uniq(entry.ports.map(port => port?.pin)).length !== entry.ports.length
    || entry.ports.some(port => !port || !allPins.has(port.pin) || !validName(port.name))) throw new Error('The reusable block has invalid ports.');
  return { id, kind, name, design, ports: entry.ports };
}

export function readReusePack(pack) {
  if (pack?.format !== 'brodus-library' || pack.version !== 1 || !Array.isArray(pack.entries) || pack.entries.length > 150) {
    throw new Error('Choose a Brodus library JSON file containing up to 150 entries.');
  }
  const entries = pack.entries.map(readReuseEntry);
  if (uniq(entries.map(item => item.id)).length !== entries.length) throw new Error('The library contains duplicate entry IDs.');
  return entries;
}

export const reusePack = entries => ({ format: 'brodus-library', version: 1, entries });

function safeBoardPosition(base, draft, initial, count) {
  const blocked = report => report.issues.filter(issue => issue.level === 'error' && !issue.text.includes(' is unrouted between ')).map(issue => issue.text);
  const before = new Set(blocked(boardChecks(base, netlist(base))));
  const circuit = netlist(draft);
  const applied = initial(0, 0);
  if (count && draft.components.filter(c => partOf(c).footprint).length > 0) {
    const offsets = [0, 6, -6, 12, -12, 18, -18];
    for (const x of offsets) {
      for (const y of offsets) {
        initial(x, y);
        if (blocked(boardChecks(draft, circuit)).every(issue => before.has(issue))) return;
      }
    }
    initial(applied.x, applied.y);
    throw new Error('No safe board position for this block. Make room on the PCB or place the parts separately.');
  }
}

export function insertReuse(base, value, options = {}) {
  const entry = readReuseEntry(value);
  const draft = clone(base);
  const point = options.point ?? { x: 155, y: 155 + Math.min(1400, base.components.length * 23) };
  if (![point.x, point.y].every(Number.isFinite)) throw new Error('Choose a valid schematic position.');
  if (entry.kind === 'device') {
    const component = addComponent(draft, 'D', point.x, point.y, entry.device);
    if (partOf(component).footprint) {
      const pads = pinNumbers(component).map(pin => padSpec(component, pin));
      const start = {
        x: Math.max(component.bx, 1 - Math.min(...pads.map(pad => pad.x - pad.diameter / 2))),
        y: Math.max(component.by, 1 - Math.min(...pads.map(pad => pad.y - pad.diameter / 2))),
      };
      safeBoardPosition(base, draft, (x, y) => {
        component.bx = start.x + x; component.by = start.y + y; return { x, y };
      }, 1);
    }
    return { project: readProject(draft), refs: [component.id], ports: [] };
  }
  const design = entry.design;
  const sx = point.x - Math.min(...design.components.map(c => c.x));
  const sy = point.y - Math.min(...design.components.map(c => c.y));
  const ids = new Map(), byVia = new Map();
  const startFootprints = draft.components.length;
  const labels = new Map();
  const usedLabels = new Set(netlist(base).nets.map(net => net.name.toLowerCase()));
  const label = name => {
    if (!name) return '';
    if (!labels.has(name)) {
      let next = name, n = 2;
      while (usedLabels.has(next.toLowerCase())) next = name.slice(0, 26) + '_' + n++;
      labels.set(name, next);
      usedLabels.add(next.toLowerCase());
    }
    return labels.get(name);
  };
  for (const c of design.components) {
    const next = addComponent(draft, c.kind, c.x + sx, c.y + sy, c.device);
    const id = next.id;
    Object.assign(next, clone(c), { id, x: c.x + sx, y: c.y + sy });
    ids.set(c.id, id);
  }
  const pin = key => {
    const [id, number] = refPin(key);
    return pinKey(ids.get(id), number);
  };
  for (const wire of design.wires) draft.wires.push({ ...wire, a: pin(wire.a), b: pin(wire.b), name: label(wire.name),
    points: wire.points.map(p => movedPoint(p, sx, sy)) });
  const keepCopper = options.copper !== false;
  const initialVias = draft.vias.length, initialTracks = draft.traces.length;
  if (keepCopper) {
    for (const via of design.vias) {
      let i = 1;
      while (draft.vias.some(item => item.id === '@V' + i)) i++;
      const id = '@V' + i;
      byVia.set(via.id, id);
      draft.vias.push({ ...via, id, anchor: pin(via.anchor) });
    }
    const endpoint = key => key.startsWith('@') ? byVia.get(key) : pin(key);
    for (const trace of design.traces) draft.traces.push({ ...trace, a: endpoint(trace.a), b: endpoint(trace.b), points: trace.points });
  }
  const physical = design.components.filter(c => partOf(c).footprint);
  const candidate = options.board ?? { x: 6, y: 6 };
  const firstX = physical.length ? Math.min(...physical.flatMap(c => pinNumbers(c).map(p => pcbPad(c, p).x))) : 0;
  const firstY = physical.length ? Math.min(...physical.flatMap(c => pinNumbers(c).map(p => pcbPad(c, p).y))) : 0;
  const transformBoard = (x, y) => {
    const bx = x + candidate.x - firstX, by = y + candidate.y - firstY;
    for (const [i, source] of design.components.entries()) {
      const c = draft.components[startFootprints + i];
      c.bx = source.bx + bx; c.by = source.by + by;
    }
    if (keepCopper) {
      for (const [i, via] of design.vias.entries()) Object.assign(draft.vias[initialVias + i], movedPoint(via, bx, by));
      for (const [i, trace] of design.traces.entries()) draft.traces[initialTracks + i].points = trace.points.map(p => movedPoint(p, bx, by));
    }
    return { x, y };
  };
  safeBoardPosition(base, draft, transformBoard, physical.length);
  const refs = [...ids.values()];
  const ports = entry.ports.map(port => ({ ...port, pin: pin(port.pin) }));
  if (entry.kind === 'module') {
    draft.modules ??= [];
    draft.modules.push({ id: makeKey(), name: entry.name, members: refs, ports });
  }
  return { project: readProject(draft), refs, ports };
}
