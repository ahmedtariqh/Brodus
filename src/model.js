export const parts = {
  R: { name: 'Resistor', prefix: 'R', value: '1k', pins: 2, footprint: 'Axial resistor · 7.62 mm', pitch: 7.62 },
  C: { name: 'Capacitor', prefix: 'C', value: '100n', pins: 2, footprint: 'Radial capacitor · 2.54 mm', pitch: 2.54 },
  L: { name: 'Inductor', prefix: 'L', value: '1m', pins: 2, footprint: 'Axial inductor · 7.62 mm', pitch: 7.62 },
  V: { name: 'DC voltage', prefix: 'V', value: '5', pins: 2 },
  P: { name: 'Pulse voltage', prefix: 'V', value: '5', pins: 2 },
  I: { name: 'DC current', prefix: 'I', value: '1m', pins: 2 },
  J: { name: 'Connector', prefix: 'J', value: '1×2', pins: 2, footprint: 'Pin header · 2.54 mm', pitch: 2.54 },
  G: { name: 'Ground', prefix: 'G', value: '', pins: 1 },
  N: { name: 'Junction', prefix: 'N', value: '', pins: 1 },
};
export const layers = ['F.Cu', 'B.Cu'];
export const pinKey = (id, pin) => id + ':' + pin;
export const refPin = (key) => key.split(':');
export const clamp = (value, low, high) => Math.min(high, Math.max(low, value));
export const grid = (value, step) => Number((Math.round(value / step) * step).toFixed(3));
export const pointEqual = (a, b) => a.x === b.x && a.y === b.y;
export const clone = (project) => structuredClone(project);
const printable = (value, limit) => typeof value === 'string' && value.length <= limit && !/[\u0000-\u001f\u007f]/.test(value);

export function readDevice(value) {
  if (!value || !printable(value.name, 64) || !value.name.trim() || !/^[A-Z]$/.test(value.prefix)
    || !Array.isArray(value.pins) || value.pins.length < 1 || value.pins.length > 32) throw new Error('A device needs a name, one-letter prefix, and 1–32 pins.');
  const pins = value.pins.map(pin => {
    if (!pin || !printable(pin.name, 40) || !['left', 'right'].includes(pin.side)) throw new Error('Each device pin needs a name and side.');
    if (!pin.pad) return { name: pin.name, side: pin.side };
    const { x, y, diameter, drill } = pin.pad;
    if (![x, y, diameter, drill].every(Number.isFinite) || Math.abs(x) > 75 || Math.abs(y) > 75
      || drill < .15 || diameter > 12 || diameter <= drill) throw new Error('A device pad needs valid position, diameter, and drill dimensions in millimeters.');
    return { name: pin.name, side: pin.side, pad: { x, y, diameter, drill } };
  });
  if (pins.some(pin => pin.pad) && !pins.every(pin => pin.pad)) throw new Error('Provide a pad for each pin, or make a symbol-only device.');
  const pads = pins.map(pin => pin.pad).filter(Boolean);
  if (pads.some((pad, i) => pads.slice(i + 1).some(other => Math.hypot(pad.x - other.x, pad.y - other.y) < (pad.diameter + other.diameter) / 2))) {
    throw new Error('Device pads overlap. Review the footprint dimensions.');
  }
  return { name: value.name.trim(), prefix: value.prefix, pins };
}

export function partOf(component) {
  if (component.kind !== 'D') return parts[component.kind];
  const d = component.device;
  return { name: d.name, prefix: d.prefix, value: d.name, pins: d.pins.length, footprint: d.pins[0].pad ? d.name : null };
}

export const pinNumbers = component => Array.from({ length: partOf(component).pins }, (_, i) => i + 1);
export function padSpec(component, pin) {
  if (component.kind === 'D') return component.device.pins[pin - 1]?.pad;
  const spec = partOf(component);
  return spec?.footprint && [1, 2].includes(pin) ? { x: (pin === 1 ? -1 : 1) * spec.pitch / 2, y: 0, diameter: 1.7, drill: .85 } : undefined;
}

export function customPinOffset(component, pin) {
  const pins = component.device.pins, side = pins[pin - 1].side;
  const onSide = pins.map((item, i) => ({ ...item, i })).filter(item => item.side === side);
  return { x: side === 'left' ? -82 : 82, y: (onSide.findIndex(item => item.i === pin - 1) - (onSide.length - 1) / 2) * 18 };
}

export function csvCell(value) {
  const text = String(value);
  const safe = /^[=+\-@\t\r]/.test(text) ? "'" + text : text;
  return '"' + safe.replaceAll('"', '""') + '"';
}

export function validParameters(value, allowRemoval = false) {
  return value && typeof value === 'object' && !Array.isArray(value) && Object.keys(value).length <= 32
    && Object.entries(value).every(([name, text]) => /^[a-zA-Z][a-zA-Z0-9 _./-]{0,39}$/.test(name)
      && ((allowRemoval && text === null) || (typeof text === 'string' && text.length <= 160 && !/[\u0000-\u001f\u007f]/.test(text))));
}

export function emptyProject() {
  return { version: 1, title: 'Untitled board', width: 50, height: 36, clearance: 0.2, minWidth: 0.25,
    components: [], wires: [], traces: [], vias: [] };
}

export function ruleWidth(project, net) {
  return Math.max(project.minWidth, project.rules?.nets?.find(rule => rule.name === net)?.minWidth ?? 0);
}

export function ruleLayer(project, net, layer) {
  const allowed = project.rules?.nets?.find(rule => rule.name === net)?.layer;
  return !allowed || allowed === layer;
}

export function hitsKeepout(project, layer, a, b, radius) {
  for (const zone of project.rules?.keepouts ?? []) {
    if (zone.layer && zone.layer !== layer) continue;
    const x1 = zone.x - radius, x2 = zone.x + zone.width + radius;
    const y1 = zone.y - radius, y2 = zone.y + zone.height + radius;
    const inside = p => p.x >= x1 && p.x <= x2 && p.y >= y1 && p.y <= y2;
    if (inside(a) || inside(b)) return true;
    const corners = [{ x: x1, y: y1 }, { x: x2, y: y1 }, { x: x2, y: y2 }, { x: x1, y: y2 }];
    if (corners.some((point, i) => segmentDistance({ a, b }, { a: point, b: corners[(i + 1) % 4] }) < 1e-8)) return true;
  }
  return false;
}

export function demoProject() {
  const component = (id, kind, x, y, angle, bx = 10, by = 10, boardAngle = 0) =>
    ({ id, kind, value: parts[kind].value, x, y, angle, bx, by, boardAngle });
  const wire = (a, b, name = '', points = []) => ({ a, b, name, points });
  return {
    ...emptyProject(), title: 'RC Pulse Filter',
    components: [
      component('V1', 'P', 150, 240, 90), component('R1', 'R', 360, 150, 0, 23.81, 10),
      component('C1', 'C', 510, 240, 90, 32.54, 22, 90), component('J1', 'J', 240, 240, 90, 10, 16, 90),
      component('J2', 'J', 630, 240, 90, 42, 16, 90), component('G1', 'G', 360, 350, 0),
      component('N1', 'N', 240, 150, 0), component('N2', 'N', 510, 150, 0),
      component('N3', 'N', 360, 330, 0), component('N4', 'N', 240, 330, 0),
      component('N5', 'N', 510, 330, 0),
    ],
    wires: [
      wire('V1:1', 'N1:1', '', [{ x: 150, y: 150 }]), wire('J1:1', 'N1:1'),
      wire('N1:1', 'R1:1', 'IN'), wire('R1:2', 'N2:1', 'OUT'), wire('N2:1', 'C1:1'),
      wire('N2:1', 'J2:1', '', [{ x: 630, y: 150 }]), wire('G1:1', 'N3:1'),
      wire('V1:2', 'N4:1', '', [{ x: 150, y: 330 }]), wire('J1:2', 'N4:1'),
      wire('N4:1', 'N3:1'), wire('N3:1', 'N5:1'), wire('C1:2', 'N5:1'),
      wire('N5:1', 'J2:2', '', [{ x: 630, y: 330 }]),
    ],
    traces: [
      { a: 'J1:1', b: 'R1:1', layer: 'F.Cu', width: 0.4, points: [{ x: 12, y: 14.73 }, { x: 16.73, y: 10 }] },
      { a: 'R1:2', b: 'C1:1', layer: 'F.Cu', width: 0.4, points: [{ x: 32.54, y: 14.92 }] },
      { a: 'J2:1', b: 'C1:1', layer: 'F.Cu', width: 0.4, points: [{ x: 36, y: 14.73 }, { x: 33, y: 17.73 }] },
      { a: 'J1:2', b: 'C1:2', layer: 'B.Cu', width: 0.4, points: [{ x: 16, y: 23.27 }] },
      { a: 'C1:2', b: 'J2:2', layer: 'B.Cu', width: 0.4, points: [{ x: 39, y: 23.27 }] },
    ],
  };
}

export function addComponent(project, kind, x, y, device) {
  const custom = kind === 'D' ? readDevice(device) : null;
  const spec = partOf(custom ? { kind, device: custom } : { kind });
  let number = 1;
  while (project.components.some(c => c.id === spec.prefix + number)) number++;
  const index = project.components.filter(c => partOf(c).footprint).length;
  const cols = Math.max(1, Math.floor((project.width - 6) / 9));
  const component = { id: spec.prefix + number, kind, value: spec.value, x, y, angle: 0,
    bx: clamp(5 + (index % cols) * 9, 1, project.width - 1),
    by: clamp(6 + Math.floor(index / cols) * 6, 1, project.height - 1), boardAngle: 0 };
  project.components.push(component);
  if (custom) component.device = custom;
  return component;
}

function offset(x, y, dx, dy, angle) {
  const variants = [[dx, dy], [-dy, dx], [-dx, -dy], [dy, -dx]];
  const [rx, ry] = variants[angle / 90];
  return { x: Number((x + rx).toFixed(4)), y: Number((y + ry).toFixed(4)) };
}

export function schPin(component, pin) {
  if (component.kind === 'D') {
    const p = customPinOffset(component, pin);
    return offset(component.x, component.y, p.x, p.y, component.angle);
  }
  const dx = partOf(component).pins === 1 ? 0 : pin === 1 ? -36 : 36;
  return offset(component.x, component.y, dx, 0, component.angle);
}

export function pcbPad(component, pin) {
  const pad = padSpec(component, pin);
  return pad ? offset(component.bx, component.by, pad.x, pad.y, component.boardAngle) : undefined;
}

export function boardEndpoint(project, key) {
  if (key.startsWith('@')) return project.vias.find(via => via.id === key);
  const [id, pin] = refPin(key);
  const component = project.components.find(c => c.id === id);
  return component && pcbPad(component, Number(pin));
}

export function endpointNet(project, circuit, key) {
  if (!key.startsWith('@')) return circuit.byPin.get(key);
  const via = project.vias.find(item => item.id === key);
  return via && circuit.byPin.get(via.anchor);
}

export function traceNet(project, circuit, trace) {
  const a = endpointNet(project, circuit, trace.a);
  const b = endpointNet(project, circuit, trace.b);
  return a && a === b && a.pins.length > 1 ? a : undefined;
}

export function tracePoints(project, trace) {
  return [boardEndpoint(project, trace.a), ...trace.points, boardEndpoint(project, trace.b)]
    .filter((point, index, array) => index === 0 || !pointEqual(point, array[index - 1]));
}

function groups(keys) {
  const parents = new Map(keys.map(key => [key, key]));
  function root(key) {
    while (parents.get(key) !== key) {
      parents.set(key, parents.get(parents.get(key)));
      key = parents.get(key);
    }
    return key;
  }
  return { root, join(a, b) { parents.set(root(b), root(a)); } };
}

export function netlist(project) {
  const keys = project.components.flatMap(c => pinNumbers(c).map(pin => pinKey(c.id, pin)));
  const sets = groups(keys);
  for (const wire of project.wires) sets.join(wire.a, wire.b);
  const grounds = project.components.filter(c => c.kind === 'G').map(c => pinKey(c.id, 1));
  for (const ground of grounds.slice(1)) sets.join(grounds[0], ground);
  const byRoot = new Map();
  const byPin = new Map();
  for (const key of keys) {
    const root = sets.root(key);
    if (!byRoot.has(root)) byRoot.set(root, { pins: [], labels: [] });
    const net = byRoot.get(root);
    net.pins.push(key);
    byPin.set(key, net);
  }
  for (const wire of project.wires) {
    const labels = byPin.get(wire.a).labels;
    if (wire.name && !labels.includes(wire.name)) labels.push(wire.name);
  }
  const ground = byPin.get(grounds[0]);
  const used = new Set(['gnd']);
  const nets = [...byRoot.values()];
  const issues = [];
  for (const [index, net] of nets.entries()) {
    const preferred = net.labels[0] || 'N$' + (index + 1);
    const duplicate = used.has(preferred.toLowerCase());
    net.name = net === ground ? 'GND' : preferred;
    if (net !== ground) {
      let suffix = 2;
      while (used.has(net.name.toLowerCase())) net.name = preferred + '_' + suffix++;
      used.add(net.name.toLowerCase());
    }
    net.node = net === ground ? '0' : 'n' + (index + 1);
    if ((net !== ground && duplicate && net.labels.length) || net.labels.length > 1) {
      issues.push({ level: 'warn', text: 'Conflicting net labels on ' + net.name + '. Check the connected wires.' });
    }
  }
  if (!ground) issues.push({ level: 'warn', text: 'No ground symbol. Simulation needs a reference.' });
  for (const c of project.components) {
    if (c.kind === 'D') {
      if (pinNumbers(c).some(pin => byPin.get(pinKey(c.id, pin)).pins.length === 1)) issues.push({ level: 'warn', text: c.id + ' has unconnected device pins.' });
      continue;
    }
    if (partOf(c).pins !== 2) continue;
    const a = byPin.get(pinKey(c.id, 1));
    const b = byPin.get(pinKey(c.id, 2));
    if (a.pins.length === 1 || b.pins.length === 1) issues.push({ level: 'warn', text: c.id + ' has an unconnected pin.' });
    if ('VPI'.includes(c.kind) && a === b) issues.push({ level: 'error', text: c.id + ' has both source pins on the same net.' });
  }
  return { nets, byPin, issues };
}

export function deleteComponent(project, id) {
  const owns = key => key.startsWith(id + ':');
  const vias = new Set(project.vias.filter(via => owns(via.anchor)).map(via => via.id));
  project.components = project.components.filter(c => c.id !== id);
  project.wires = project.wires.filter(w => !owns(w.a) && !owns(w.b));
  project.vias = project.vias.filter(via => !vias.has(via.id));
  project.traces = project.traces.filter(t => !owns(t.a) && !owns(t.b) && !vias.has(t.a) && !vias.has(t.b));
  if (project.modules) project.modules = project.modules.map(module => ({ ...module,
    members: module.members.filter(ref => ref !== id), ports: module.ports.filter(port => !owns(port.pin)),
  })).filter(module => module.members.length);
}

export function boardChecks(project, circuit) {
  const issues = [];
  const physical = project.components.filter(c => partOf(c).footprint);
  const pads = physical.flatMap(c => pinNumbers(c).map(pin => ({ ...pcbPad(c, pin), id: pinKey(c.id, pin), radius: padSpec(c, pin).diameter / 2 })));
  const vias = project.vias.map(via => ({ ...via, radius: 0.45 }));
  const inside = (p, radius) => p.x - radius >= project.clearance && p.y - radius >= project.clearance
    && p.x + radius <= project.width - project.clearance && p.y + radius <= project.height - project.clearance;
  for (const p of [...pads, ...vias]) {
    if (!inside(p, p.radius)) issues.push({ level: 'error', text: p.id + ' violates the board-edge clearance.' });
  }
  for (const via of vias) {
    if (layers.some(layer => hitsKeepout(project, layer, via, via, via.radius + project.clearance))) {
      issues.push({ level: 'error', text: via.id + ' enters a routing keepout.' });
    }
  }
  const physicalKeys = new Set(pads.map(p => p.id));
  const sets = groups([...physicalKeys, ...vias.map(v => v.id)]);
  const segments = [];
  for (const trace of project.traces) {
    const description = trace.a + ' → ' + trace.b;
    const net = traceNet(project, circuit, trace);
    if (!net) issues.push({ level: 'error', text: description + ' no longer connects one schematic net.' });
    if (trace.width < ruleWidth(project, net?.name)) issues.push({ level: 'error', text: description + ' is narrower than the minimum track width.' });
    if (!ruleLayer(project, net?.name, trace.layer)) issues.push({ level: 'error', text: description + ' uses a disallowed copper layer.' });
    const points = tracePoints(project, trace);
    if (points.length < 2) issues.push({ level: 'error', text: description + ' has no physical length.' });
    if (!points.every(p => inside(p, trace.width / 2))) issues.push({ level: 'error', text: description + ' violates board-edge clearance.' });
    if (points.some((p, i) => i > 0 && hitsKeepout(project, trace.layer, points[i - 1], p, trace.width / 2 + project.clearance))) {
      issues.push({ level: 'error', text: description + ' enters a routing keepout.' });
    }
    if (net && points.length > 1) sets.join(trace.a, trace.b);
    for (let i = 1; i < points.length; i++) {
      segments.push({ a: points[i - 1], b: points[i], radius: trace.width / 2, net, trace, description });
    }
  }
  const conductors = [...pads, ...vias];
  const collision = (distance, left, right) => distance < left + right + project.clearance - 1e-8;
  for (const [index, a] of conductors.entries()) {
    for (const b of conductors.slice(index + 1)) {
      if (endpointNet(project, circuit, a.id) !== endpointNet(project, circuit, b.id)
        && collision(Math.hypot(a.x - b.x, a.y - b.y), a.radius, b.radius)) {
        issues.push({ level: 'error', text: 'Copper clearance between ' + a.id + ' and ' + b.id + '.' });
      }
    }
  }
  const flagged = new Set();
  const flag = (a, b) => {
    const key = a + ' / ' + b;
    if (!flagged.has(key)) issues.push({ level: 'error', text: 'Copper clearance between ' + a + ' and ' + b + '.' });
    flagged.add(key);
  };
  for (const [index, segment] of segments.entries()) {
    for (const p of conductors) {
      if (segment.net && segment.net === endpointNet(project, circuit, p.id)) continue;
      if (collision(pointSegment(p, segment.a, segment.b), p.radius, segment.radius)) flag(segment.description, p.id);
    }
    for (const other of segments.slice(index + 1)) {
      if (segment.trace === other.trace || segment.trace.layer !== other.trace.layer
        || (segment.net && segment.net === other.net)) continue;
      if (collision(segmentDistance(segment, other), segment.radius, other.radius)) flag(segment.description, other.description);
    }
  }
  const unrouted = [];
  for (const net of circuit.nets) {
    const connected = new Map();
    for (const pin of net.pins.filter(key => physicalKeys.has(key))) connected.set(sets.root(pin), pin);
    const endpoints = [...connected.values()];
    for (let i = 1; i < endpoints.length; i++) unrouted.push({ a: endpoints[i - 1], b: endpoints[i], net });
  }
  for (const { a, b, net } of unrouted) issues.push({ level: 'error', text: net.name + ' is unrouted between ' + a + ' and ' + b + '.' });
  if (!physical.length) issues.push({ level: 'warn', text: 'There are no physical footprints on the board.' });
  return { issues, unrouted };
}

export function pointSegment(p, a, b) {
  const dx = b.x - a.x, dy = b.y - a.y;
  const denominator = dx * dx + dy * dy;
  const t = denominator ? clamp(((p.x - a.x) * dx + (p.y - a.y) * dy) / denominator, 0, 1) : 0;
  return Math.hypot(p.x - a.x - dx * t, p.y - a.y - dy * t);
}

export function segmentDistance(s, t) {
  const cross = (a, b, c) => (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
  if (cross(s.a, s.b, t.a) * cross(s.a, s.b, t.b) < 0
    && cross(t.a, t.b, s.a) * cross(t.a, t.b, s.b) < 0) return 0;
  return Math.min(pointSegment(s.a, t.a, t.b), pointSegment(s.b, t.a, t.b),
    pointSegment(t.a, s.a, s.b), pointSegment(t.b, s.a, s.b));
}

export function readProject(value) {
  const error = detail => { throw new Error('Invalid Brodus project. ' + detail); };
  const number = (v, low, high) => Number.isFinite(v) && v >= low && v <= high;
  const point = (p, max = 2000) => p && number(p.x, -max, max) && number(p.y, -max, max);
  const text = (v, length) => typeof v === 'string' && v.length <= length && !/[\u0000-\u001f\u007f]/.test(v);
  const bounded = (list, limit) => Array.isArray(list) && list.length <= limit;
  if (!value || value.version !== 1 || !text(value.title, 100) || !number(value.width, 10, 200)
    || !number(value.height, 10, 200) || !number(value.clearance, 0.05, 3) || !number(value.minWidth, 0.05, 3)
    || !bounded(value.components, 200) || !bounded(value.wires, 500) || !bounded(value.traces, 350)
    || !bounded(value.vias, 150)) error('The file must use schema 1 and valid board limits.');
  const ids = new Set();
  const pins = new Set();
  const pads = new Set();
  const angles = [0, 90, 180, 270];
  for (const c of value.components) {
    if (!point(c) || !(c.kind === 'D' || Object.hasOwn(parts, c.kind)) || !/^[A-Z][1-9]\d{0,3}$/.test(c.id) || ids.has(c.id)
      || !text(c.value, 64) || !angles.includes(c.angle) || !angles.includes(c.boardAngle)
      || !number(c.bx, -200, 400) || !number(c.by, -200, 400)) error('A component is malformed.');
    if (c.parameters !== undefined && !validParameters(c.parameters)) error('A component parameter is malformed.');
    if (c.kind === 'D') readDevice(c.device);
    ids.add(c.id);
    for (const i of pinNumbers(c)) {
      pins.add(pinKey(c.id, i));
      if (padSpec(c, i)) pads.add(pinKey(c.id, i));
    }
  }
  const ends = new Set(pads);
  for (const via of value.vias) {
    if (!point(via, 400) || !/^@V[1-9]\d{0,3}$/.test(via.id) || ends.has(via.id) || !pads.has(via.anchor)) error('A via is malformed.');
    ends.add(via.id);
  }
  function link(item, keys, limit, max) {
    return item && keys.has(item.a) && keys.has(item.b) && item.a !== item.b
      && bounded(item.points, limit) && item.points.every(p => point(p, max));
  }
  if (value.wires.some(w => !link(w, pins, 16, 2000) || !text(w.name, 32))) error('A wire is malformed.');
  if (value.traces.some(t => !link(t, ends, 16, 400) || !layers.includes(t.layer) || !number(t.width, 0.05, 3))) error('A trace is malformed.');
  if (value.modules !== undefined && (!bounded(value.modules, 150) || value.modules.some(module =>
    !module || !text(module.id, 64) || !text(module.name, 80) || !bounded(module.members, 200) || !module.members.length
    || module.members.some(id => !ids.has(id)) || !bounded(module.ports, 256) || module.ports.some(port =>
      !port || !pins.has(port.pin) || !module.members.includes(refPin(port.pin)[0]) || !text(port.name, 80)))
    || new Set(value.modules.map(module => module.id)).size !== value.modules.length)) error('A module instance is malformed.');
  if (value.rules !== undefined) {
    const rules = value.rules;
    const validLayer = item => item.layer === undefined || layers.includes(item.layer);
    if (!rules || typeof rules !== 'object' || Array.isArray(rules) || Object.keys(rules).some(k => !['nets', 'keepouts'].includes(k))
      || (rules.nets !== undefined && (!bounded(rules.nets, 100) || rules.nets.some(rule => !rule || !text(rule.name, 100)
        || !rule.name || !validLayer(rule) || (rule.minWidth !== undefined && !number(rule.minWidth, 0.05, 3)))
        || new Set(rules.nets.map(rule => rule.name)).size !== rules.nets.length))
      || (rules.keepouts !== undefined && (!bounded(rules.keepouts, 100) || rules.keepouts.some(zone => !point(zone, 400)
        || !validLayer(zone) || !number(zone.width, 0.05, 400) || !number(zone.height, 0.05, 400))))) error('A routing rule is malformed.');
  }
  return value;
}
