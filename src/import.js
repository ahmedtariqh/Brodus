import { addComponent, emptyProject, readProject } from './model.js';
import { parseValue, pulse } from './simulate.js';

export function detectImport(filename, text = '') {
  const extension = filename.toLowerCase().split('.').at(-1);
  if (['json', 'copperlab'].includes(extension) || /^\s*\{/.test(text)) return 'copperlab';
  if (['cir', 'sp', 'spice', 'net'].includes(extension)) return 'spice';
  if (extension === 'kicad_pcb' || /^\s*\(kicad_pcb\b/.test(text)) return 'kicad-board';
  if (extension === 'kicad_sch' || /^\s*\(kicad_sch\b/.test(text)) return 'kicad-schematic';
  if (extension === 'pcbdoc') return 'altium-board';
  if (extension === 'brd' && /<eagle[\s>]/i.test(text)) return 'eagle-board';
  return 'unsupported';
}

const spiceName = /^[a-z0-9_.$:+/-]{1,32}$/i;

function sourceValue(tokens, kind, line) {
  const content = tokens.join(' ');
  const stepped = content.match(/^PULSE\s*\(([^)]+)\)(?:\s+AC\s+(\S+))?$/i);
  if (kind === 'V' && stepped) {
    const [low, high, delay, rise, fall, width, period, ...extra] = stepped[1].trim().split(/[\s,]+/);
    if (extra.length || [low, delay, rise, fall, width, period].map(parseValue).some((n, i) =>
      Math.abs(n - [0, pulse.delay, pulse.edge, pulse.edge, pulse.width, pulse.period][i]) > 1e-13)
      || (stepped[2] && parseValue(stepped[2]) !== parseValue(high))) throw new Error('Unsupported pulse timing on line ' + line + '.');
    parseValue(high);
    return { kind: 'P', value: high };
  }
  const data = content.match(/^(?:DC\s+)?(\S+)(?:\s+AC\s+(\S+))?$/i);
  if (!data || (data[2] && parseValue(data[1]) !== parseValue(data[2]))) throw new Error('Unsupported source expression on line ' + line + '.');
  parseValue(data[1]);
  return { kind, value: data[1] };
}

function importSpice(text) {
  const lines = text.replace(/^\uFEFF/, '').split(/\r?\n/);
  const title = lines.shift()?.replace(/^\s*\*?\s*/, '').trim().slice(0, 100);
  const project = { ...emptyProject(), title: title || 'Imported SPICE circuit' };
  const nodes = new Map();
  const refs = new Set();
  const notes = [];
  const labels = new Map();
  let ended = false;
  function connect(node, pin) {
    const key = node.toLowerCase();
    if (!nodes.has(key)) nodes.set(key, { name: node, pins: [] });
    nodes.get(key).pins.push(pin);
  }
  for (const [index, raw] of lines.entries()) {
    const line = index + 2;
    const content = raw.trim();
    if (!content) continue;
    if (content.startsWith('*')) {
      const label = content.match(/^\*\s+(n\d+)\s*=\s*(.{1,32})$/i);
      if (label) labels.set(label[1].toLowerCase(), label[2]);
      continue;
    }
    if (ended) throw new Error('Content after .end on line ' + line + '.');
    if (/^\.end$/i.test(content)) { ended = true; continue; }
    if (/^\.(op|tran|ac)(?:\s|$)/i.test(content)) { notes.push('Analysis directive on line ' + line + ' was left as a simulation setup choice.'); continue; }
    const [reference, a, b, ...value] = content.split(/\s+/);
    const initial = reference[0]?.toUpperCase();
    if (!['R', 'C', 'L', 'V', 'I'].includes(initial) || !spiceName.test(reference)
      || typeof a !== 'string' || typeof b !== 'string' || !spiceName.test(a) || !spiceName.test(b)
      || !value.length || refs.has(reference.toLowerCase())) throw new Error('Unsupported or duplicate SPICE element on line ' + line + '.');
    refs.add(reference.toLowerCase());
    const { kind, value: numeric } = 'VI'.includes(initial) ? sourceValue(value, initial, line) : { kind: initial, value: value[0] };
    if ('VI'.includes(initial) && !value.some(token => token.toUpperCase() === 'AC')) {
      notes.push('Source ' + reference + ' has no explicit AC stimulus. Brodus uses its entered amplitude in AC mode.');
    }
    const amount = parseValue(numeric);
    if ('RCL'.includes(kind) && (value.length !== 1 || amount <= 0)) throw new Error('Unsupported passive value on line ' + line + '.');
    const number = project.components.length;
    if (number >= 80) throw new Error('SPICE import supports up to 80 modeled components.');
    const component = addComponent(project, kind, 140 + (number % 5) * 130, 110 + Math.floor(number / 5) * 70);
    component.value = numeric;
    component.parameters = { 'SPICE Reference': reference };
    connect(a, component.id + ':1');
    connect(b, component.id + ':2');
  }
  if (!refs.size) throw new Error('The deck has no supported circuit elements.');
  if (!nodes.has('0')) throw new Error('The SPICE deck needs a reference node named 0.');
  for (const [index, [key, node]] of [...nodes.entries()].entries()) {
    const marker = addComponent(project, key === '0' ? 'G' : 'N', 76 + (index % 10) * 68, 160 + Math.ceil(refs.size / 5) * 70 + Math.floor(index / 10) * 45);
    for (const [i, pin] of node.pins.entries()) {
      project.wires.push({ a: marker.id + ':1', b: pin, name: key === '0' || i ? '' : (labels.get(key) ?? node.name), points: [] });
    }
  }
  notes.push('The schematic uses generated placement and reference designators. Original SPICE references are stored as parameters.');
  return { project: readProject(project), notes };
}

export function importEditable(filename, text) {
  const format = detectImport(filename, text);
  if (format === 'copperlab') return { project: readProject(JSON.parse(text)), notes: [], format };
  if (format === 'spice') return { ...importSpice(text), format };
  throw new Error('Use the Integrations tab to open supported native CAD files.');
}
