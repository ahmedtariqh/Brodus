import { netlist, pinKey, csvCell } from './model.js';

export const pulse = { delay: 1e-4, width: 4.5e-4, period: 1e-3, edge: 1e-6 };
const scales = { t: 1e12, g: 1e9, meg: 1e6, k: 1e3, m: 1e-3, u: 1e-6, n: 1e-9, p: 1e-12, f: 1e-15 };

export function parseValue(text) {
  const match = String(text).trim().replace(/[μµ]/g, 'u').match(/^([+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?)(meg|[tgkmunpf])?$/i);
  const value = match ? Number(match[1]) * (scales[match[2]?.toLowerCase()] ?? 1) : NaN;
  if (!Number.isFinite(value)) throw new Error('Use a number with a SPICE suffix such as 1k, 2.2u, or 10meg.');
  return value;
}

export function circuitElements(project) {
  const circuit = netlist(project);
  const elements = project.components.filter(c => 'RCLVPI'.includes(c.kind)).map(c => {
    let value;
    try { value = parseValue(c.value); }
    catch (error) { throw new Error(c.id + '. ' + error.message); }
    if ('RCL'.includes(c.kind) && !(value > 0)) throw new Error(c.id + ' must have a positive value.');
    const a = circuit.byPin.get(pinKey(c.id, 1));
    const b = circuit.byPin.get(pinKey(c.id, 2));
    if (a.pins.length === 1 || b.pins.length === 1) throw new Error(c.id + ' has an unconnected pin.');
    if (a === b) throw new Error(c.id + ' has both pins on the same net.');
    return { id: c.id, kind: c.kind, value, a: a.node, b: b.node };
  });
  const active = new Set(elements.flatMap(el => [el.a, el.b]));
  if (!elements.length || !active.has('0')) throw new Error('Connect at least one modeled component to a ground reference.');
  return { elements, nets: circuit.nets.filter(n => active.has(n.node) && n.node !== '0') };
}

function solve(matrix, vector) {
  const n = vector.length;
  for (let i = 0; i < n; i++) {
    let pivot = i;
    for (let row = i + 1; row < n; row++) {
      if (Math.abs(matrix[row][i]) > Math.abs(matrix[pivot][i])) pivot = row;
    }
    if (Math.abs(matrix[pivot][i]) < 1e-18) throw new Error('Singular circuit. Check for floating nodes, DC return paths, or conflicting ideal sources.');
    [matrix[i], matrix[pivot]] = [matrix[pivot], matrix[i]];
    [vector[i], vector[pivot]] = [vector[pivot], vector[i]];
    for (let row = i + 1; row < n; row++) {
      if (!matrix[row][i]) continue;
      const factor = matrix[row][i] / matrix[i][i];
      for (let col = i + 1; col < n; col++) matrix[row][col] -= factor * matrix[i][col];
      vector[row] -= factor * vector[i];
    }
  }
  for (let row = n - 1; row >= 0; row--) {
    for (let col = row + 1; col < n; col++) vector[row] -= matrix[row][col] * vector[col];
    vector[row] /= matrix[row][row];
    if (!Number.isFinite(vector[row])) throw new Error('The circuit is numerically unstable at these settings.');
  }
  return vector;
}

function pulseAt(time, amplitude) {
  if (time < pulse.delay) return 0;
  const phase = (time - pulse.delay) % pulse.period;
  const scale = Math.min(phase / pulse.edge, 1, Math.max(0, (pulse.width + 2 * pulse.edge - phase) / pulse.edge));
  return amplitude * scale;
}

export function simulate(project, settings = {}) {
  const { mode = 'tran', duration = 0.002, steps = 500, low = 10, high = 1e6 } = settings;
  if (!['op', 'tran', 'ac'].includes(mode)) throw new Error('Unknown simulation mode.');
  if (mode !== 'op' && (!Number.isInteger(steps) || steps < 2 || steps > 2000)) throw new Error('Use between 2 and 2,000 samples.');
  if (mode === 'tran' && !(duration >= 1e-12 && duration <= 60)) throw new Error('Enter a duration from 1 ps to 60 seconds.');
  if (mode === 'ac' && !(low >= 1e-9 && high > low && high <= 1e12)) throw new Error('Enter increasing frequencies from 1 nHz to 1 THz.');
  const { elements, nets } = circuitElements(project);
  const nodes = new Map(nets.map((net, index) => [net.node, index]));
  const branches = elements.filter(e => 'VPL'.includes(e.kind));
  const count = nodes.size + branches.length;
  const matrixSize = mode === 'ac' ? count * 2 : count;
  const samples = mode === 'op' ? 1 : steps;
  if (matrixSize > 96 || matrixSize ** 3 * samples > 120e6) throw new Error('This circuit and sample count exceed the built-in solver budget.');
  const branchIds = new Map(branches.map((branch, i) => [branch.id, nodes.size + i]));
  const state = new Map();
  const series = nets.map(({ name }) => ({ name, values: [], phase: [] }));
  const x = [];
  const dt = duration / steps;
  for (let sample = 0; sample < samples; sample++) {
    const time = (sample + 1) * dt;
    const frequency = low * (high / low) ** (sample / Math.max(samples - 1, 1));
    const omega = 2 * Math.PI * frequency;
    const matrix = Array.from({ length: matrixSize }, () => new Float64Array(matrixSize));
    const rhs = new Float64Array(matrixSize);
    const stamp = (row, col, real, imag = 0) => {
      if (row === undefined || col === undefined) return;
      matrix[row][col] += real;
      if (mode === 'ac') {
        matrix[row + count][col + count] += real;
        matrix[row + count][col] += imag;
        matrix[row][col + count] -= imag;
      }
    };
    const inject = (row, amount) => { if (row !== undefined) rhs[row] += amount; };
    for (const e of elements) {
      const a = nodes.get(e.a), b = nodes.get(e.b), k = branchIds.get(e.id);
      const memory = state.get(e.id) ?? 0;
      const conductance = (real, imag = 0) => {
        stamp(a, a, real, imag);
        stamp(b, b, real, imag);
        stamp(a, b, -real, -imag);
        stamp(b, a, -real, -imag);
      };
      if (e.kind === 'R') conductance(1 / e.value);
      if (e.kind === 'C' && mode === 'ac') conductance(0, omega * e.value);
      if (e.kind === 'C' && mode === 'tran') {
        conductance(e.value / dt);
        inject(a, memory * e.value / dt);
        inject(b, -memory * e.value / dt);
      }
      if (e.kind === 'I') {
        inject(a, -e.value);
        inject(b, e.value);
      }
      if (k !== undefined) {
        stamp(a, k, 1);
        stamp(b, k, -1);
        stamp(k, a, 1);
        stamp(k, b, -1);
        if (e.kind === 'V') inject(k, e.value);
        if (e.kind === 'P') inject(k, mode === 'ac' ? e.value : mode === 'tran' ? pulseAt(time, e.value) : 0);
        if (e.kind === 'L' && mode === 'ac') stamp(k, k, 0, -omega * e.value);
        if (e.kind === 'L' && mode === 'tran') {
          stamp(k, k, -e.value / dt);
          inject(k, -memory * e.value / dt);
        }
      }
    }
    const result = solve(matrix, rhs);
    if (mode === 'tran') {
      for (const e of elements) {
        if (e.kind === 'C') state.set(e.id, (result[nodes.get(e.a)] ?? 0) - (result[nodes.get(e.b)] ?? 0));
        if (e.kind === 'L') state.set(e.id, result[branchIds.get(e.id)]);
      }
    }
    x.push(mode === 'ac' ? frequency : mode === 'tran' ? time : 0);
    for (const [i, curve] of series.entries()) {
      curve.values.push(mode === 'ac' ? Math.hypot(result[i], result[i + count]) : result[i]);
      if (mode === 'ac') curve.phase.push(Math.atan2(result[i + count], result[i]) * 180 / Math.PI);
    }
  }
  return { mode, x, series };
}

export function spice(project) {
  const { elements, nets } = circuitElements(project);
  const mapping = nets.map(net => '* ' + net.node + ' = ' + net.name);
  const lines = elements.map(e => {
    const stimulus = e.kind === 'P'
      ? 'PULSE(0 ' + e.value + ' 100u 1u 1u 450u 1m) AC ' + e.value
      : String(e.value) + ('VI'.includes(e.kind) ? ' AC ' + e.value : '');
    const prefix = e.kind === 'P' ? 'V' : e.kind;
    return prefix + e.id + ' ' + e.a + ' ' + e.b + ' ' + stimulus;
  });
  return [project.title || 'Brodus circuit', ...mapping, ...lines, '.op', '.tran 4u 2m uic', '.ac dec 30 10 1meg', '.end', ''].join('\n');
}

export function waveformCsv(result) {
  const headings = [{ ac: 'Frequency (Hz)', tran: 'Time (s)', op: 'Operating point' }[result.mode],
    ...result.series.flatMap(curve => result.mode === 'ac' ? [curve.name + ' (V)', curve.name + ' phase (deg)'] : [curve.name + ' (V)'])];
  const rows = result.x.map((x, i) => [x,
    ...result.series.flatMap(curve => result.mode === 'ac' ? [curve.values[i], curve.phase[i]] : [curve.values[i]])].join(','));
  return [headings.map(csvCell).join(','), ...rows, ''].join('\n');
}
