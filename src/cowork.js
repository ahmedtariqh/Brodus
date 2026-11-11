import { applyEdits, describeChanges } from './edits.js';
import { boardChecks, netlist, partOf, pointEqual, schPin, tracePoints } from './model.js';
import { designChecks } from './jobs.js';
import { suggestRoutes } from './router.js';
import { simulate } from './simulate.js';

const isUnrouted = issue => issue.text.includes(' is unrouted between ');
const gateIssues = report => [...report.electrical, ...report.pcb].filter(issue => issue.level === 'error' && !isUnrouted(issue));
const permittedSketch = new Set(['component_add', 'wire_add']);
export const alertDefaults = { electrical: true, routing: true, layout: true, efficiency: true, stretch: 1.8 };

export function friendlyAlerts(project, preferences = {}, availableChecks) {
  const options = { ...alertDefaults, ...preferences };
  const circuit = netlist(project);
  const checks = availableChecks ?? designChecks(project);
  const alerts = [];
  const add = (category, title, detail, action, severity = 'tip') => {
    if (options[category]) alerts.push({ category, title, detail, action, severity });
  };
  for (const issue of checks.electrical) add('electrical', issue.level === 'error' ? 'Check this electrical connection' : 'Review the schematic',
    issue.text, 'Highlight the affected net or inspect the component pins.', issue.level);
  for (const issue of checks.pcb.filter(item => !isUnrouted(item))) add('layout', 'Review a PCB constraint', issue.text,
    'Inspect the highlighted copper and adjust placement, layer, or track geometry.', issue.level);
  for (const gap of checks.unrouted) add('routing', 'A connection still needs copper', gap.net + ' · ' + gap.a + ' → ' + gap.b,
    'Ask for a route preview or use Route to place it manually.', 'warn');
  for (const trace of project.traces) {
    const points = tracePoints(project, trace);
    if (points.length < 2) continue;
    const direct = Math.hypot(points[0].x - points.at(-1).x, points[0].y - points.at(-1).y);
    const total = points.slice(1).reduce((sum, point, i) => sum + Math.hypot(point.x - points[i].x, point.y - points[i].y), 0);
    if (direct > 1 && total / direct >= options.stretch) add('efficiency', 'This trace takes a long detour',
      trace.a + ' → ' + trace.b + ' · ' + total.toFixed(1) + ' mm routed for ' + direct.toFixed(1) + ' mm straight-line distance.',
      'Review nearby placement or compare with a new route. Existing constraints may justify the detour.');
  }
  if (options.electrical && project.components.some(c => c.kind === 'G') && !checks.electrical.length
    && project.components.some(c => 'VPI'.includes(c.kind))) {
    try { simulate(project, { mode: 'op' }); }
    catch (error) { add('electrical', 'The DC operating point needs review', error.message, 'Check floating nodes and ideal source loops.', 'warn'); }
  }
  return alerts;
}

function protectExistingNets(before, after) {
  const prior = netlist(before), next = netlist(after);
  for (const joined of next.nets) {
    const oldNets = new Set(joined.pins.map(pin => prior.byPin.get(pin)).filter(net => net?.pins.length > 1));
    if (oldNets.size > 1) throw new Error('The proposal would merge existing connected nets: ' + [...oldNets].map(n => n.name).join(', ') + '.');
  }
}

function protectSymbolPlacement(before, after) {
  const existing = new Set(before.components.map(c => c.id));
  const symbols = after.components.filter(c => c.kind !== 'N');
  for (const [i, a] of symbols.entries()) {
    for (const b of symbols.slice(i + 1)) {
      if (existing.has(a.id) && existing.has(b.id)) continue;
      if (Math.abs(a.x - b.x) < 49 && Math.abs(a.y - b.y) < 40) throw new Error('New symbol ' + a.id + ' overlaps ' + b.id + '.');
      for (let ap = 1; ap <= partOf(a).pins; ap++) {
        for (let bp = 1; bp <= partOf(b).pins; bp++) {
          if (pointEqual(schPin(a, ap), schPin(b, bp))) throw new Error('New sketch would place two symbol pins at the same point.');
        }
      }
    }
  }
}

export function validateCoworkEdits(before, operations, optimize = false) {
  const replace = optimize && operations?.[0]?.op === 'track_delete';
  if (!Array.isArray(operations) || operations.length > 80 || operations.some(item =>
    !permittedSketch.has(item?.op) && !['track_add', 'via_add'].includes(item?.op) && !(replace && item === operations[0]))) {
    throw new Error('Cowork may add symbols, wires, vias or tracks within the proposal limit.');
  }
  const baseline = designChecks(before);
  const after = operations.length ? applyEdits(before, operations).project : before;
  protectExistingNets(before, after);
  protectSymbolPlacement(before, after);
  const checks = designChecks(after);
  if (replace) {
    const previous = before.traces[operations[0].index];
    if (operations.slice(1).some(item => !['track_add', 'via_add'].includes(item.op))
      || !operations.slice(1).some(item => item.op === 'track_add')
      || checks.unrouted.length > baseline.unrouted.length) throw new Error('Optimizing a track must preserve routed connectivity.');
    const start = operations.slice(1).filter(item => item.op === 'track_add');
    const connected = new Set([previous.a]);
    for (let i = 0; i < start.length; i++) {
      for (const item of start) {
        if (connected.has(item.a)) connected.add(item.b);
        if (connected.has(item.b)) connected.add(item.a);
      }
    }
    const replacement = after.traces.slice(after.traces.length - start.length);
    if (!connected.has(previous.b) || start.some(item => !connected.has(item.a) || item.width < previous.width)
      || replacement.reduce((sum, track) => sum + routeLength(after, track), 0) >= routeLength(before, previous) - .05) {
      throw new Error('An optimized replacement must shorten the original path, preserve its width, and connect the same endpoints.');
    }
  }
  const existing = new Set(gateIssues(baseline).map(issue => issue.text));
  const regressions = gateIssues(checks).filter(issue => !existing.has(issue.text));
  if (regressions.length) throw new Error('Proposal blocked by project checks. ' + regressions.slice(0, 5).map(issue => issue.text).join(' '));
  return { after, checks, changes: describeChanges(before, after) };
}

function routeLength(project, track) {
  const points = tracePoints(project, track);
  return points.slice(1).reduce((sum, point, i) => sum + Math.hypot(point.x - points[i].x, point.y - points[i].y), 0);
}

export function optimizeTrace(project, index, options = {}) {
  if (!Number.isInteger(index) || !project.traces[index]) throw new Error('Select an existing track to optimize.');
  const old = project.traces[index];
  const reduced = { ...project, traces: project.traces.filter((_, i) => i !== index) };
  const routing = suggestRoutes(reduced, { ...options, layer: old.layer, width: old.width,
    routes: [{ a: old.a, b: old.b }] });
  if (!routing.operations.length) return { operations: [], skipped: routing.skipped, unrouted: designChecks(project).unrouted.length,
    summary: 'The router did not find a replacement path.' };
  const operations = [{ op: 'track_delete', index }, ...routing.operations];
  const after = applyEdits(project, operations).project;
  const original = routeLength(project, old);
  const replacement = after.traces.slice(reduced.traces.length).reduce((sum, track) => sum + routeLength(after, track), 0);
  if (replacement >= original - .05) return { operations: [], skipped: [], unrouted: designChecks(project).unrouted.length,
    summary: 'The replacement offers no meaningful length reduction.' };
  const { checks, changes } = validateCoworkEdits(project, operations, true);
  return { operations, changes, checks, skipped: [], optimized: true, unrouted: checks.unrouted.length,
    summary: 'Trace length falls from ' + original.toFixed(2) + ' mm to ' + replacement.toFixed(2) + ' mm.' };
}

export function coworkProposal(project, plan = {}, preferences) {
  const sketch = plan.operations ?? [];
  if (!Array.isArray(sketch) || sketch.length > 60 || sketch.some(item => !permittedSketch.has(item?.op))) {
    throw new Error('Sketch proposals can add symbols and wires. Routing requests must use the router.');
  }
  const { after: sketched } = validateCoworkEdits(project, sketch);
  const route = plan.route === true || Array.isArray(plan.routes);
  const routing = route ? suggestRoutes(sketched, { routes: plan.routes, layer: plan.layer, width: plan.width, maxVias: plan.maxVias }) : { operations: [], skipped: [] };
  const operations = sketch.concat(routing.operations);
  const { after, checks, changes } = validateCoworkEdits(project, operations);
  return {
    summary: typeof plan.summary === 'string' ? plan.summary.slice(0, 400) : 'Review the proposed design changes.',
    operations, changes, checks, skipped: routing.skipped,
    alerts: friendlyAlerts(after, preferences, checks),
    unrouted: boardChecks(after, netlist(after)).unrouted.length,
  };
}
