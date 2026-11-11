import { readDevice } from './model.js';
import { deviceEntry } from './reuse.js';

function sexpr(text) {
  const stack = [[]];
  const tokens = /\s+|[()]|"(?:[^"\\]|\\.)*"|[^\s()"\x00]+/gy;
  let offset = 0;
  while (offset < text.length) {
    const token = tokens.exec(text);
    if (!token) throw new Error('Invalid KiCad library syntax near character ' + offset + '.');
    const word = token[0];
    offset = tokens.lastIndex;
    if (word === '(') {
      if (stack.length > 70) throw new Error('KiCad library nesting exceeds the limit.');
      const list = [];
      stack.at(-1).push(list);
      stack.push(list);
    } else if (word === ')') {
      if (stack.length === 1) throw new Error('KiCad library parentheses are unbalanced.');
      stack.pop();
    } else if (!/^\s/.test(word)) {
      stack.at(-1).push(word.startsWith('"') ? word.slice(1, -1).replace(/\\(.)/g, '$1') : word);
    }
  }
  if (stack.length !== 1 || stack[0].length !== 1 || !Array.isArray(stack[0][0])) throw new Error('Invalid KiCad library document.');
  return stack[0][0];
}
const all = (node, key) => node.filter(item => Array.isArray(item) && item[0] === key);
const one = (node, key) => all(node, key)[0];
const numbered = pins => pins.length > 0 && pins.length <= 32 && pins.every((pin, i) => String(pin.number) === String(i + 1));

export function inspectKiCadLibrary(filename, text) {
  const tree = sexpr(text.replace(/^\uFEFF/, ''));
  const entries = [], index = [], notes = [];
  if (tree[0] === 'footprint' || tree[0] === 'module') {
    const name = tree[1];
    const pads = all(tree, 'pad');
    const input = pads.map(pad => {
      const at = one(pad, 'at'), size = one(pad, 'size'), drill = one(pad, 'drill'), layers = one(pad, 'layers');
      return { number: pad[1], shape: pad[3], kind: pad[2], at, size, drill, layers };
    }).sort((a, b) => Number(a.number) - Number(b.number));
    let reason;
    if (!numbered(input) || input.some(p => p.kind !== 'thru_hole' || p.shape !== 'circle' || p.size?.[1] !== p.size?.[2]
      || p.drill?.length !== 2 || !p.at || !p.layers?.includes('*.Cu'))) reason = 'Editable conversion requires consecutively numbered, round plated through-hole pads.';
    if (!reason) {
      try {
        const pins = input.map((p, i) => ({ name: 'Pin ' + p.number, side: i < Math.ceil(input.length / 2) ? 'left' : 'right',
          pad: { x: Number(p.at[1]), y: Number(p.at[2]), diameter: Number(p.size[1]), drill: Number(p.drill[1]) } }));
        entries.push(deviceEntry(readDevice({ name, prefix: 'U', pins })));
      } catch (error) { reason = error.message; }
    }
    index.push({ name, kind: 'footprint', pads: input.length, editable: !reason, reason });
    if (!reason) notes.push('The editable device uses the imported pad positions and dimensions. Native graphics and other footprint metadata stay in the original file.');
  } else if (tree[0] === 'kicad_symbol_lib') {
    for (const symbol of all(tree, 'symbol')) {
      const name = symbol[1];
      const nested = all(symbol, 'symbol');
      const declaredUnits = new Set(nested.map(unit => String(unit[1]).match(/_(\d+)_\d+$/)?.[1]).filter(n => n && n !== '0'));
      const pinList = [...all(symbol, 'pin'), ...nested.flatMap(unit => all(unit, 'pin'))].map(pin =>
        ({ number: one(pin, 'number')?.[1], name: one(pin, 'name')?.[1], x: Number(one(pin, 'at')?.[1]) }))
        .sort((a, b) => Number(a.number) - Number(b.number));
      const prefix = all(symbol, 'property').find(prop => prop[1] === 'Reference')?.[2] ?? 'U';
      const footprint = all(symbol, 'property').find(prop => prop[1] === 'Footprint')?.[2];
      let reason;
      if (one(symbol, 'extends') || declaredUnits.size > 1 || !numbered(pinList)) reason = 'Derived, multi-unit, alternate, or nonsequential pins are preserved in the native library.';
      else if (entries.length >= 150) reason = 'The editable library entry limit was reached.';
      if (!reason) {
        try {
          entries.push(deviceEntry(readDevice({ name, prefix: /^[A-Z]$/.test(prefix) ? prefix : 'U',
            pins: pinList.map(pin => ({ name: pin.name ?? String(pin.number), side: pin.x > 0 ? 'right' : 'left' })) })));
        } catch (error) { reason = error.message; }
      }
      index.push({ name, kind: 'symbol', pins: pinList.length, footprint, editable: !reason, reason });
    }
    notes.push('Editable symbols use a generic body and named pins. Original shapes, electrical pin types, and multi-unit definitions remain in the native library.');
  } else throw new Error('Expected a KiCad symbol library or footprint.');
  return { filename, entries, index, notes };
}
