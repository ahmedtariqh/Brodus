import { partOf, pinNumbers, padSpec, customPinOffset, schPin, pcbPad, pinKey, boardEndpoint, endpointNet, traceNet, tracePoints, pointEqual } from './model.js';

export const esc = value => String(value).replace(/[&<>"']/g, ch => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[ch]);
export const layerColor = { 'F.Cu': '#fa8e72', 'B.Cu': '#72b1fa' };
const polyline = points => points.map(p => p.x + ',' + p.y).join(' ');
const sampleColors = ['#76e8c7', '#ffc286', '#89b7ff', '#ed9fe2', '#e5de87', '#d2bcff'];
export const sampleColor = index => sampleColors[index % sampleColors.length];

export function orthogonal(points) {
  return points.flatMap((point, i) => {
    const previous = points[i - 1];
    return previous && point.x !== previous.x && point.y !== previous.y
      ? [{ x: point.x, y: previous.y }, point] : [point];
  });
}

const symbols = {
  R: '<path d="M-36 0h12l4-9 8 18 8-18 8 18 8-18 8 18 4-9h12"/>',
  C: '<path d="M-36 0h29m14 0h29M-7-14v28M7-14v28"/>',
  L: '<path d="M-36 0h12a6 7 0 0 1 12 0 6 7 0 0 1 12 0 6 7 0 0 1 12 0 6 7 0 0 1 12 0h12"/>',
  V: '<circle r="21"/><path d="M-36 0h15m42 0h15M-14 0h8m-4-4v8M7 0h8"/>',
  P: '<circle r="21"/><path d="M-36 0h15m42 0h15M-11 6h6V-6H5V6h6"/>',
  I: '<circle r="21"/><path d="M-36 0h15m42 0h15M-12 0h24m-7-6 7 6-7 6"/>',
  J: '<rect x="-22" y="-13" width="44" height="26" rx="3"/><path d="M-36 0h24m24 0h24"/><circle cx="-9" r="3"/><circle cx="9" r="3"/>',
  G: '<path d="M0 0v10m-13 0h26m-9 5h-8m1 5h6"/>',
  N: '<circle r="3.5" fill="#76e8c7" stroke="#76e8c7"/>',
};

function dotGrid(box, size, board = false) {
  const d = board ? 0.085 : 1;
  return '<defs><pattern id="grid" width="' + size + '" height="' + size
    + '" patternUnits="userSpaceOnUse"><circle cx="' + d + '" cy="' + d + '" r="' + d + '" fill="#3a5060" opacity=".65"/></pattern></defs>'
    + '<rect x="' + box.x + '" y="' + box.y + '" width="' + box.w + '" height="' + box.h + '" fill="url(#grid)"/>';
}

function wireShape(points, color, id) {
  const xy = polyline(points);
  const hit = id === undefined ? '' : '<polyline data-wire="' + id + '" class="target" points="' + xy + '" fill="none" stroke="transparent" stroke-width="13"/>';
  return '<polyline points="' + xy + '" fill="none" stroke="' + color + '" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"/>' + hit;
}

function deviceGraphic(c) {
  const offsets = pinNumbers(c).map(pin => customPinOffset(c, pin));
  const y = Math.max(25, ...offsets.map(pin => Math.abs(pin.y) + 12));
  return '<rect x="-64" y="' + (-y) + '" width="128" height="' + (y * 2) + '" rx="6" fill="#172631"/>'
    + offsets.map((pin, i) => '<path d="M' + pin.x + ' ' + pin.y + 'h' + (pin.x < 0 ? 18 : -18) + '"/>'
      + '<text x="' + (pin.x < 0 ? -58 : 58) + '" y="' + (pin.y + 4) + '" text-anchor="' + (pin.x < 0 ? 'start' : 'end')
      + '" fill="#ffc286" stroke="none" font-size="9">' + esc(c.device.pins[i].name.slice(0, 9) || (i + 1)) + '</text>').join('');
}

export function drawSchematic(project, state, circuit, box) {
  const components = new Map(project.components.map(c => [c.id, c]));
  const endpoint = key => { const [id, pin] = key.split(':'); return schPin(components.get(id), Number(pin)); };
  const content = [dotGrid(box, 15)];
  content.push('<rect x="48" y="58" width="704" height="387" rx="4" fill="none" stroke="#344553" stroke-dasharray="6 7"/>',
    '<text x="66" y="82" font-size="10" fill="#94a6b4" letter-spacing="2">SCHEMATIC / SHEET 01</text>');
  for (const [index, wire] of project.wires.entries()) {
    const path = orthogonal([endpoint(wire.a), ...wire.points, endpoint(wire.b)]);
    const active = (state.selection?.type === 'wire' && state.selection.id === index)
      || circuit.byPin.get(wire.a).name === state.highlight;
    content.push(wireShape(path, active ? '#ffca88' : '#70cdb1', index));
    if (wire.name) {
      const from = path[0], to = path[1];
      content.push('<text pointer-events="none" x="' + ((from.x + to.x) / 2) + '" y="' + ((from.y + to.y) / 2 - 9)
        + '" text-anchor="middle" fill="#9debd6" stroke="#111b25" stroke-width="4" font-size="12">' + esc(wire.name) + '</text>');
    }
  }
  if (state.draft?.a && state.cursor) {
    content.push(wireShape(orthogonal([endpoint(state.draft.a), ...state.draft.points, state.cursor]), '#ffca88'));
  }
  for (const c of project.components) {
    const selected = state.selection?.type === 'component' && state.selection.id === c.id;
    const accent = selected ? '#fbd4a9' : '#ffc286';
    content.push('<g transform="translate(' + c.x + ' ' + c.y + ')"><g data-component="' + c.id + '" class="part" transform="rotate(' + c.angle + ')">'
      + '<rect x="-25" y="-20" width="50" height="40" fill="transparent"/>'
      + '<g fill="none" stroke="' + accent + '" stroke-width="' + (selected ? 2.7 : 2.05) + '" stroke-linecap="round" stroke-linejoin="round">'
      + (c.kind === 'D' ? deviceGraphic(c) : symbols[c.kind]) + '</g></g>');
    if (!'NG'.includes(c.kind)) {
      const vertical = c.angle % 180 !== 0;
      const dx = vertical ? 25 : 0;
      const anchor = vertical ? 'start' : 'middle';
      const dy = c.kind === 'D' ? -Math.max(34, ...pinNumbers(c).map(pin => Math.abs(customPinOffset(c, pin).y) + 23)) : vertical ? -5 : -24;
      const display = c.kind === 'P' ? c.value + ' V pulse' : c.kind === 'V' ? c.value + ' V DC' : c.kind === 'I' ? c.value + ' A DC' : c.value;
      content.push('<g pointer-events="none" text-anchor="' + anchor + '" font-size="13"><text x="' + dx + '" y="' + dy
        + '" fill="#f0f5f7" stroke="#111b25" stroke-width="4">' + c.id + '</text><text x="' + dx + '" y="' + (c.kind === 'D' ? dy - 14 : vertical ? 12 : 28)
        + '" fill="#aebecb" stroke="#111b25" stroke-width="4">' + esc(display) + '</text></g>');
    }
    content.push('</g>');
    for (const i of pinNumbers(c)) {
      const p = schPin(c, i), key = pinKey(c.id, i);
      const active = state.draft?.a === key || circuit.byPin.get(key).name === state.highlight;
      content.push('<circle cx="' + p.x + '" cy="' + p.y + '" r="' + (c.kind === 'N' ? 2 : 3.8)
        + '" fill="' + (active ? '#ffca88' : '#172a33') + '" stroke="#8bdac2" stroke-width="1.25"/>',
      '<circle data-pin="' + key + '" aria-label="' + key + '" class="target" cx="' + p.x + '" cy="' + p.y + '" r="10" fill="transparent"/>');
    }
  }
  if (state.tool === 'place' && state.cursor) {
    const p = state.cursor;
    content.push('<circle pointer-events="none" cx="' + p.x + '" cy="' + p.y + '" r="12" fill="none" stroke="#ffc286" stroke-dasharray="3 4"/>');
  }
  return content.join('');
}

export function drawBoard(project, state, circuit, checks, box) {
  const placed = project.components.filter(c => partOf(c).footprint);
  const content = [dotGrid(box, 1), '<rect x="0" y="0" width="' + project.width + '" height="' + project.height
    + '" rx=".15" fill="#183b35" fill-opacity=".83" stroke="#91ccae" stroke-width=".12"/>'];
  for (const zone of project.rules?.keepouts ?? []) {
    if (zone.layer && !state.visible[zone.layer]) continue;
    content.push('<rect x="' + zone.x + '" y="' + zone.y + '" width="' + zone.width + '" height="' + zone.height
      + '" fill="#c476a5" fill-opacity=".18" stroke="#e29fcb" stroke-width=".12" stroke-dasharray=".35 .35"/>');
  }
  content.push('<rect x=".5" y=".5" width="' + (project.width - 1) + '" height="' + (project.height - 1)
    + '" fill="none" stroke="#558373" stroke-width=".07" stroke-dasharray=".5 .35"/>',
  '<text x="1.4" y="2.1" fill="#a3cbbd" font-size=".65" letter-spacing=".11">TWO-LAYER BOARD / 1.6 MM</text>',
  '<text x="' + (project.width / 2) + '" y="' + (project.height + 2.2) + '" text-anchor="middle" fill="#a9b9c6" font-size=".78">'
    + project.width + ' × ' + project.height + ' mm</text>');
  if (state.rats) {
    for (const item of checks.unrouted) {
      const a = boardEndpoint(project, item.a), b = boardEndpoint(project, item.b);
      content.push('<line x1="' + a.x + '" y1="' + a.y + '" x2="' + b.x + '" y2="' + b.y
        + '" stroke="' + (item.net.name === state.highlight ? '#ffce92' : '#b6c0a4') + '" stroke-width=".10" stroke-dasharray=".43 .30"/>');
    }
  }
  for (const layer of ['B.Cu', 'F.Cu']) {
    if (!state.visible[layer]) continue;
    for (const [index, trace] of project.traces.entries()) {
      if (trace.layer !== layer) continue;
      const net = traceNet(project, circuit, trace);
      const active = (state.selection?.type === 'trace' && state.selection.id === index) || (net && net.name === state.highlight);
      const points = polyline(tracePoints(project, trace));
      content.push('<polyline points="' + points + '" fill="none" stroke="' + (!net ? '#ff436a' : active ? '#ffdf9e' : layerColor[layer])
        + '" stroke-width="' + trace.width + '" stroke-linecap="round" stroke-linejoin="round" opacity="' + (layer === state.layer ? 1 : .69) + '"/>',
      '<polyline data-trace="' + index + '" class="target" points="' + points + '" fill="none" stroke="transparent" stroke-width="' + Math.max(trace.width, .9) + '"/>');
    }
  }
  if (state.draft?.a && state.cursor) {
    const route = [boardEndpoint(project, state.draft.a), ...state.draft.points, state.cursor];
    content.push('<polyline pointer-events="none" points="' + polyline(route) + '" fill="none" stroke="' + layerColor[state.layer]
      + '" stroke-dasharray=".65 .3" stroke-linecap="round" stroke-width="' + state.routeWidth + '"/>');
  }
  for (const c of placed) {
    const pads = pinNumbers(c).map(pin => padSpec(c, pin));
    const bound = axis => [Math.min(...pads.map(p => p[axis] - p.diameter / 2)) - .3,
      Math.max(...pads.map(p => p[axis] + p.diameter / 2)) + .3];
    const [left, right] = bound('x'), [top, bottom] = bound('y');
    const selected = state.selection?.type === 'component' && state.selection.id === c.id;
    content.push('<g data-component="' + c.id + '" class="part" transform="translate(' + c.bx + ' ' + c.by + ') rotate(' + c.boardAngle + ')">'
      + '<rect x="' + left + '" y="' + top + '" width="' + (right - left) + '" height="' + (bottom - top) + '" rx=".25" fill="#25382f" fill-opacity=".5" stroke="'
      + (selected ? '#f9ca98' : '#a4b493') + '" stroke-width=".11"/></g>',
    '<text pointer-events="none" x="' + (c.bx + (c.boardAngle % 180 ? 2.5 : 0)) + '" y="' + (c.by - (c.boardAngle % 180 ? 0 : 1.65))
      + '" text-anchor="' + (c.boardAngle % 180 ? 'start' : 'middle') + '" fill="#f0e6c7" stroke="#183b35" stroke-width=".24" font-size=".83">' + c.id + '</text>');
    for (const pin of pinNumbers(c)) {
      const key = pinKey(c.id, pin), p = pcbPad(c, pin);
      content.push(pad(p, key, 'pad', circuit.byPin.get(key).name === state.highlight || state.draft?.a === key, pads[pin - 1].diameter / 2, pads[pin - 1].drill / 2));
    }
  }
  for (const via of project.vias) {
    content.push(pad(via, via.id, 'via', state.selection?.id === via.id || endpointNet(project, circuit, via.id)?.name === state.highlight
      || state.draft?.a === via.id, .45, .20));
  }
  return content.join('');
}

function pad(p, id, type, selected, radius, hole) {
  return '<circle cx="' + p.x + '" cy="' + p.y + '" r="' + radius + '" fill="' + (selected ? '#fff0b7' : '#e9b875')
    + '" stroke="#ffdc99" stroke-width=".07"/><circle cx="' + p.x + '" cy="' + p.y + '" r="' + hole + '" fill="#111b25"/>'
    + '<circle data-' + type + '="' + id + '" class="target" cx="' + p.x + '" cy="' + p.y + '" r="' + Math.max(radius, .7) + '" fill="transparent"/>';
}

const fmt = value => Number(value.toPrecision(4)).toString();

export function chart(result, visible, phase) {
  const entries = result.series.map((curve, index) => ({ curve, index })).filter(({ curve }) => visible.has(curve.name));
  const data = entries.flatMap(({ curve }) => phase ? curve.phase : curve.values);
  const low = phase ? Math.min(-10, ...data) : Math.min(0, ...data);
  const high = phase ? Math.max(10, ...data) : Math.max(.001, ...data);
  const ac = result.mode === 'ac';
  const first = ac ? Math.log10(result.x[0]) : 0;
  const last = ac ? Math.log10(result.x.at(-1)) : result.x.at(-1);
  const tx = x => 66 + 674 * (x - first) / (last - first);
  const ty = y => 239 - 213 * (y - low) / (high - low);
  const gridlines = [];
  for (let i = 0; i <= 5; i++) {
    const x = first + (last - first) * i / 5;
    const y = low + (high - low) * i / 5;
    gridlines.push('<path d="M' + tx(x) + ' 26V239 M66 ' + ty(y) + 'H740" stroke="#344657" fill="none"/>',
      '<text x="' + tx(x) + '" y="258" text-anchor="middle">' + fmt(ac ? 10 ** x : x * 1000) + '</text>',
      '<text x="57" y="' + (ty(y) + 4) + '" text-anchor="end">' + fmt(y) + '</text>');
  }
  return '<svg viewBox="0 0 765 287" role="img" aria-label="Simulated node voltage chart" xmlns="http://www.w3.org/2000/svg">'
    + '<rect x="66" y="26" width="674" height="213" fill="#101922"/>'
    + '<g fill="#abbac6" font-size="10" font-family="monospace">' + gridlines.join('')
    + '<text x="66" y="16">' + (phase ? 'Phase (degrees)' : 'Voltage (V)') + '</text><text x="740" y="279" text-anchor="end">'
    + (ac ? 'Frequency (Hz, log)' : 'Time (ms)') + '</text></g>'
    + entries.map(({ curve, index }) => '<polyline fill="none" stroke="' + sampleColor(index) + '" stroke-width="2.1" points="'
      + (phase ? curve.phase : curve.values).map((y, i) => tx(ac ? Math.log10(result.x[i]) : result.x[i]).toFixed(2) + ',' + ty(y).toFixed(2)).join(' ') + '"/>').join('')
    + '</svg>';
}
