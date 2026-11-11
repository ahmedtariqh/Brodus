import { boardChecks, boardEndpoint, endpointNet, hitsKeepout, layers, netlist, partOf, padSpec, pcbPad, pinNumbers, pinKey, pointEqual, pointSegment, ruleLayer, ruleWidth, segmentDistance, traceNet, tracePoints } from './model.js';

const directions = [[1, 0], [-1, 0], [0, 1], [0, -1], [1, 1], [-1, 1], [1, -1], [-1, -1]];
const distance = (a, b) => Math.hypot(a.x - b.x, a.y - b.y);
const cell = 4;

class MinQueue {
  values = [];
  push(item) {
    const heap = this.values;
    let index = heap.length;
    heap.push(item);
    while (index > 0) {
      const parent = (index - 1) >> 1;
      if (heap[parent].score <= item.score) break;
      heap[index] = heap[parent];
      index = parent;
    }
    heap[index] = item;
  }
  pop() {
    const heap = this.values;
    const first = heap[0], last = heap.pop();
    if (!heap.length) return first;
    let index = 0;
    while (2 * index + 1 < heap.length) {
      let child = 2 * index + 1;
      if (child + 1 < heap.length && heap[child + 1].score < heap[child].score) child++;
      if (last.score <= heap[child].score) break;
      heap[index] = heap[child];
      index = child;
    }
    heap[index] = last;
    return first;
  }
}

function collisionIndex(project, circuit, net, layer, margin) {
  const buckets = new Map();
  const wide = [];
  const bounds = (a, b, radius) => ({
    left: Math.floor((Math.min(a.x, b.x) - radius) / cell), right: Math.floor((Math.max(a.x, b.x) + radius) / cell),
    top: Math.floor((Math.min(a.y, b.y) - radius) / cell), bottom: Math.floor((Math.max(a.y, b.y) + radius) / cell),
  });
  const visit = ({ left, right, top, bottom }, callback) => {
    for (let x = left; x <= right; x++) {
      for (let y = top; y <= bottom; y++) callback(x + ',' + y);
    }
  };
  const add = (a, b, radius) => {
    const box = bounds(a, b, radius + margin);
    const item = { a, b, radius, box };
    if ((box.right - box.left + 1) * (box.bottom - box.top + 1) > 64) { wide.push(item); return; }
    visit(box, key => {
      if (!buckets.has(key)) buckets.set(key, []);
      buckets.get(key).push(item);
    });
  };
  for (const component of project.components.filter(c => partOf(c).footprint)) {
    for (const pin of pinNumbers(component)) {
      if (circuit.byPin.get(pinKey(component.id, pin)) === net) continue;
      const pad = pcbPad(component, pin);
      add(pad, pad, padSpec(component, pin).diameter / 2);
    }
  }
  for (const via of project.vias) if (endpointNet(project, circuit, via.id) !== net) add(via, via, .45);
  for (const trace of project.traces) {
    if (trace.layer !== layer || traceNet(project, circuit, trace) === net) continue;
    const points = tracePoints(project, trace);
    for (let i = 1; i < points.length; i++) add(points[i - 1], points[i], trace.width / 2);
  }
  const inside = p => p.x >= margin && p.x <= project.width - margin && p.y >= margin && p.y <= project.height - margin;
  return (a, b) => {
    if (!inside(a) || !inside(b) || hitsKeepout(project, layer, a, b, margin)) return false;
    let clear = true;
    const seen = new Set();
    const box = bounds(a, b, 0);
    const hits = item => {
      const d = pointEqual(item.a, item.b) ? pointSegment(item.a, a, b) : segmentDistance({ a, b }, item);
      return d < item.radius + margin - 1e-8;
    };
    for (const item of wide) {
      if (item.box.left <= box.right && item.box.right >= box.left && item.box.top <= box.bottom && item.box.bottom >= box.top
        && hits(item)) return false;
    }
    visit(box, key => {
      if (!clear) return;
      for (const item of buckets.get(key) ?? []) {
        if (seen.has(item)) continue;
        seen.add(item);
        if (hits(item)) { clear = false; return; }
      }
    });
    return clear;
  };
}

function findPath(start, finish, clear, step, budget) {
  if (clear(start, finish)) return [];
  const snap = p => ({ x: Math.round(p.x / step), y: Math.round(p.y / step) });
  const world = p => ({ x: p.x * step, y: p.y * step });
  const end = snap(finish);
  const initial = snap(start);
  const queue = new MinQueue();
  const best = new Map();
  const keyOf = p => p.x + ',' + p.y;
  const heuristic = p => distance(world(p), finish);
  const enqueue = (position, cost, previous) => {
    const key = keyOf(position);
    if ((best.get(key)?.cost ?? Infinity) <= cost) return;
    const node = { position, cost, score: cost + heuristic(position), previous };
    best.set(key, node);
    queue.push(node);
  };
  for (const [dx, dy] of [[0, 0], ...directions]) {
    const p = { x: initial.x + dx, y: initial.y + dy };
    if (clear(start, world(p))) enqueue(p, distance(start, world(p)), null);
  }
  while (queue.values.length && budget.remaining > 0) {
    const current = queue.pop();
    const p = current.position;
    if (best.get(keyOf(p)) !== current) continue;
    budget.remaining--;
    if (Math.abs(end.x - p.x) <= 1 && Math.abs(end.y - p.y) <= 1 && clear(world(p), finish)) {
      const path = [finish];
      for (let node = current; node; node = node.previous) path.push(world(node.position));
      path.push(start);
      path.reverse();
      // Shortcut collinear grid segments, keeping every emitted edge collision-checked.
      const unique = path.filter((item, i) => i === 0 || !pointEqual(item, path[i - 1]));
      return unique.slice(1, -1).filter((item, i) => {
        const a = unique[i], b = unique[i + 2];
        return Math.abs((item.x - a.x) * (b.y - item.y) - (item.y - a.y) * (b.x - item.x)) > 1e-8;
      });
    }
    for (const [dx, dy] of directions) {
      const next = { x: p.x + dx, y: p.y + dy };
      if (clear(world(p), world(next))) enqueue(next, current.cost + step * Math.hypot(dx, dy), current);
    }
  }
  return null;
}

function layeredRoute(project, circuit, net, allowed, clear, start, finish, step, maxVias, budget) {
  const gridPoint = p => ({ x: Math.round(p.x / step), y: Math.round(p.y / step) });
  const world = p => ({ x: p.x * step, y: p.y * step });
  const initial = gridPoint(start), end = gridPoint(finish);
  const drillObstacles = project.components.filter(c => partOf(c).footprint).flatMap(c => pinNumbers(c).map(pin =>
    ({ ...pcbPad(c, pin), radius: padSpec(c, pin).diameter / 2 }))).concat(project.vias.map(v => ({ ...v, radius: .45 })));
  const margin = .45 + project.clearance;
  const viaLayer = new Map(allowed.map(layer => [layer, collisionIndex(project, circuit, net, layer, margin)]));
  const viaClear = p => allowed.every(layer => viaLayer.get(layer)(p, p))
    && drillObstacles.every(item => distance(item, p) >= item.radius + margin);
  const queue = new MinQueue(), best = new Map();
  const key = p => [p.x, p.y, p.layer, p.vias].join(',');
  function add(p, cost, prev) {
    if ((best.get(key(p))?.cost ?? Infinity) <= cost) return;
    const node = { p, cost, score: cost + distance(world(p), finish), prev };
    best.set(key(p), node);
    queue.push(node);
  }
  for (const layer of allowed) {
    for (const [x, y] of [[0, 0], ...directions]) {
      const p = { x: initial.x + x, y: initial.y + y, layer, vias: 0 };
      if (clear.get(layer)(start, world(p))) add(p, distance(start, world(p)) + (layer === allowed[0] ? 0 : .15), null);
    }
  }
  while (queue.values.length && budget.remaining > 0) {
    const current = queue.pop();
    const p = current.p, here = world(p);
    if (best.get(key(p)) !== current) continue;
    budget.remaining--;
    if (p.vias && Math.abs(p.x - end.x) <= 1 && Math.abs(p.y - end.y) <= 1 && clear.get(p.layer)(here, finish)) {
      const path = [{ ...finish, layer: p.layer }];
      for (let node = current; node; node = node.prev) path.push({ ...world(node.p), layer: node.p.layer });
      path.push({ ...start, layer: path.at(-1).layer });
      return path.reverse();
    }
    for (const [dx, dy] of directions) {
      const next = { ...p, x: p.x + dx, y: p.y + dy };
      if (clear.get(p.layer)(here, world(next))) add(next, current.cost + step * Math.hypot(dx, dy), current);
    }
    if (p.vias < maxVias && viaClear(here)) {
      const layer = allowed.find(item => item !== p.layer);
      add({ ...p, layer, vias: p.vias + 1 }, current.cost + 7, current);
    }
  }
  return null;
}

function splitLayers(path, a, b, anchor, width, working) {
  const newVias = [], tracks = [];
  let segment = [path[0]], from = a;
  const push = to => {
    const unique = segment.filter((point, i) => !i || !pointEqual(segment[i - 1], point));
    const points = unique.slice(1, -1).filter((point, i) => {
      const left = unique[i], right = unique[i + 2];
      return Math.abs((point.x - left.x) * (right.y - point.y) - (point.y - left.y) * (right.x - point.x)) > 1e-8;
    }).map(({ x, y }) => ({ x, y }));
    if (unique.length < 2 || points.length > 16) return false;
    tracks.push({ a: from, b: to, width, points, layer: segment[0].layer });
    from = to;
    return true;
  };
  for (const point of path.slice(1)) {
    if (point.layer === segment[0].layer) { segment.push(point); continue; }
    if (newVias.some(via => distance(via, point) < .9 + working.clearance)) return null;
    let i = 1;
    while ([...working.vias, ...newVias].some(via => via.id === '@V' + i)) i++;
    const via = { id: '@V' + i, x: point.x, y: point.y, anchor };
    if (!push(via.id)) return null;
    newVias.push(via);
    segment = [point];
  }
  return push(b) ? { newVias, tracks } : null;
}

export function suggestRoutes(project, options = {}) {
  const circuit = netlist(project);
  const byRequest = options.routes;
  const report = boardChecks(project, circuit);
  const requests = byRequest ?? report.unrouted.slice().sort((a, b) =>
    distance(boardEndpoint(project, a.a), boardEndpoint(project, a.b)) - distance(boardEndpoint(project, b.a), boardEndpoint(project, b.b))).slice(0, 12);
  if (!Array.isArray(requests) || requests.length > 12) throw new Error('Request at most 12 connections per proposal.');
  const working = { ...project, traces: [...project.traces], vias: [...project.vias] };
  const operations = [];
  const skipped = [];
  const preferred = options.layer;
  const maxVias = options.maxVias ?? 2;
  if (!Number.isInteger(maxVias) || maxVias < 0 || maxVias > 3) throw new Error('Choose a via limit from zero to three per connection.');
  if (preferred !== undefined && !layers.includes(preferred)) throw new Error('Choose front or back copper.');
  if (options.width !== undefined && (!Number.isFinite(options.width) || options.width < .05 || options.width > 3)) {
    throw new Error('Routing width must be 0.05–3 mm.');
  }
  const ordered = preferred ? [preferred, ...layers.filter(layer => layer !== preferred)] : layers;
  const total = { remaining: 36000 };
  for (const request of requests) {
    const { a, b } = request ?? {};
    if (typeof a !== 'string' || typeof b !== 'string' || a === b || !/^(?:[A-Z]\d+:[1-9]\d?|@V\d+)$/.test(a) || !/^(?:[A-Z]\d+:[1-9]\d?|@V\d+)$/.test(b)) {
      throw new Error('Route endpoints must be distinct pad or via identifiers.');
    }
    const start = boardEndpoint(working, a), finish = boardEndpoint(working, b);
    const net = endpointNet(working, circuit, a);
    if (!start || !finish || !net || net !== endpointNet(working, circuit, b) || net.pins.length < 2 || pointEqual(start, finish)) {
      skipped.push({ a, b, reason: 'Endpoints need physical pads or vias on the same connected net.' });
      continue;
    }
    if (working.traces.some(trace => (trace.a === a && trace.b === b) || (trace.a === b && trace.b === a))) continue;
    const width = Math.max(options.width ?? .35, ruleWidth(working, net.name));
    let selected;
    const allowed = ordered.filter(candidate => ruleLayer(working, net.name, candidate));
    const clearances = new Map(allowed.map(layer => [layer, collisionIndex(working, circuit, net, layer, width / 2 + working.clearance)]));
    const step = Math.max(project.width, project.height) > 100 ? 1 : .5;
    for (const layer of allowed) {
      const clear = clearances.get(layer);
      const budget = { remaining: Math.min(6000, total.remaining) };
      const startBudget = budget.remaining;
      const points = findPath(start, finish, clear, step, budget);
      total.remaining -= startBudget - budget.remaining;
      if (!points || points.length > 16) continue;
      const path = [start, ...points, finish];
      if (!path.every((point, i) => i === 0 || clear(path[i - 1], point))) continue;
      selected = { a, b, layer, width, points };
      break;
    }
    if (!selected && maxVias && allowed.length === 2) {
      const budget = { remaining: Math.min(8500, total.remaining) };
      const startBudget = budget.remaining;
      const path = layeredRoute(working, circuit, net, allowed, clearances, start, finish, step, maxVias, budget);
      total.remaining -= startBudget - budget.remaining;
      const anchor = a.startsWith('@') ? working.vias.find(via => via.id === a).anchor : a;
      const routed = path && splitLayers(path, a, b, anchor, width, working);
      if (routed && operations.length + routed.tracks.length + routed.newVias.length <= 72) {
        for (const { id, ...via } of routed.newVias) operations.push({ op: 'via_add', ...via });
        for (const track of routed.tracks) operations.push({ op: 'track_add', ...track });
        working.vias.push(...routed.newVias);
        working.traces.push(...routed.tracks);
        continue;
      }
    }
    if (!selected) {
      skipped.push({ a, b, reason: 'No clearance-safe path found within the search budget. Try repositioning a footprint or placing a via.' });
      continue;
    }
    operations.push({ op: 'track_add', ...selected });
    working.traces.push(selected);
  }
  return { operations, skipped };
}
