import { netlist, partOf, pinNumbers, padSpec, pinKey, traceNet, tracePoints, endpointNet, boardChecks, csvCell } from './model.js';

const quote = value => '"' + String(value).replaceAll('\\', '\\\\').replaceAll('"', '\\"') + '"';
const n = value => String(Number(value.toFixed(5)));

export function bom(project) {
  const physical = project.components.filter(c => partOf(c).footprint);
  const keys = [...new Set(physical.flatMap(c => Object.keys(c.parameters ?? {})))].sort();
  const rows = [['Reference', 'Value', 'Component', 'Footprint', ...keys.map(key => 'Param: ' + key)]];
  for (const c of physical) {
    const spec = partOf(c);
    const parameters = c.parameters ?? {};
    rows.push([c.id, c.value, spec.name, spec.footprint, ...keys.map(key => Object.hasOwn(parameters, key) ? parameters[key] : '')]);
  }
  return rows.map(row => row.map(csvCell).join(',')).join('\r\n') + '\r\n';
}

const fabLayers = [
  [0, 'F.Cu', 'signal'], [31, 'B.Cu', 'signal'], [34, 'B.Paste'], [35, 'F.Paste'],
  [36, 'B.SilkS'], [37, 'F.SilkS'], [38, 'B.Mask'], [39, 'F.Mask'], [44, 'Edge.Cuts'],
  [46, 'B.CrtYd'], [47, 'F.CrtYd'], [48, 'B.Fab'], [49, 'F.Fab'],
];

export function kicadBoard(project) {
  const circuit = netlist(project);
  const invalid = project.traces.find(trace => !traceNet(project, circuit, trace) || tracePoints(project, trace).length < 2);
  if (invalid) throw new Error('Fix the invalid trace between ' + invalid.a + ' and ' + invalid.b + ' before exporting.');
  const indexes = new Map(circuit.nets.filter(net => net.pins.length > 1).map((net, i) => [net, i + 1]));
  const placed = project.components.filter(c => partOf(c).footprint);
  const output = ['(kicad_pcb (version 20241229) (generator brodus)',
    '  (general (thickness 1.6)) (paper "A4")',
    '  (layers ' + fabLayers.map(([id, layer, type = 'user']) => '(' + id + ' ' + quote(layer) + ' ' + type + ')').join(' ') + ')',
    '  (setup (pad_to_mask_clearance 0))',
    ...[...indexes].map(([net, id]) => '  (net ' + id + ' ' + quote(net.name) + ')'),
    '  (gr_rect (start 0 0) (end ' + n(project.width) + ' ' + n(project.height) + ') (stroke (width 0.05) (type solid)) (fill none) (layer "Edge.Cuts"))'];
  for (const c of placed) {
    const spec = partOf(c);
    const pads = pinNumbers(c).map(pin => padSpec(c, pin));
    const extent = axis => [Math.min(...pads.map(pad => pad[axis] - pad.diameter / 2)) - .3,
      Math.max(...pads.map(pad => pad[axis] + pad.diameter / 2)) + .3];
    const [left, right] = extent('x'), [top, bottom] = extent('y');
    const rotation = (360 - c.boardAngle) % 360;
    const yLabel = top - (c.boardAngle % 180 === 0 ? .65 : .75);
    output.push('  (footprint ' + quote(c.kind === 'D' ? spec.name : 'Brodus_' + c.kind) + ' (layer "F.Cu") (at ' + n(c.bx) + ' ' + n(c.by) + ' ' + rotation + ') (attr through_hole)',
      '    (fp_text reference ' + quote(c.id) + ' (at 0 ' + yLabel + ' 0) (layer "F.SilkS") (effects (font (size 0.85 0.85) (thickness 0.12))))',
      '    (fp_text value ' + quote(c.value) + ' (at 0 2.25 0) (layer "F.Fab") (effects (font (size 0.85 0.85) (thickness 0.12))))',
      '    (fp_rect (start ' + n(left) + ' ' + n(top) + ') (end ' + n(right) + ' ' + n(bottom) + ') (stroke (width 0.05) (type solid)) (fill none) (layer "F.CrtYd"))');
    for (const pin of pinNumbers(c)) {
      const pad = pads[pin - 1];
      const net = circuit.byPin.get(pinKey(c.id, pin));
      const assignment = indexes.has(net) ? ' (net ' + indexes.get(net) + ' ' + quote(net.name) + ')' : '';
      output.push('    (pad ' + quote(pin) + ' thru_hole circle (at ' + n(pad.x) + ' ' + n(pad.y) + ' ' + rotation
        + ') (size ' + n(pad.diameter) + ' ' + n(pad.diameter) + ') (drill ' + n(pad.drill) + ') (layers "*.Cu" "*.Mask")' + assignment + ')');
    }
    output.push('  )');
  }
  for (const via of project.vias) {
    const id = indexes.get(endpointNet(project, circuit, via.id));
    if (!id) throw new Error(via.id + ' no longer has a schematic net.');
    output.push('  (via (at ' + n(via.x) + ' ' + n(via.y) + ') (size 0.9) (drill 0.4) (layers "F.Cu" "B.Cu") (net ' + id + '))');
  }
  for (const trace of project.traces) {
    const id = indexes.get(traceNet(project, circuit, trace));
    const points = tracePoints(project, trace);
    for (let i = 1; i < points.length; i++) {
      output.push('  (segment (start ' + n(points[i - 1].x) + ' ' + n(points[i - 1].y)
        + ') (end ' + n(points[i].x) + ' ' + n(points[i].y) + ') (width ' + n(trace.width)
        + ') (layer ' + quote(trace.layer) + ') (net ' + id + '))');
    }
  }
  return output.concat(')', '').join('\n');
}

export function checkForFabrication(project) {
  const circuit = netlist(project);
  const board = boardChecks(project, circuit);
  const errors = [...circuit.issues, ...board.issues].filter(issue => issue.level === 'error');
  if (!project.components.some(c => partOf(c).footprint)) errors.push({ text: 'No physical footprints.' });
  if (errors.length) throw new Error(errors.map(issue => issue.text).join('\n'));
}
