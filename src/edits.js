import { addComponent, clone, deleteComponent, endpointNet, netlist, parts, readProject, traceNet, tracePoints, validParameters } from './model.js';

export const editFields = {
  project_set: { title: 'string', width: 'number', height: 'number', clearance: 'number', minWidth: 'number', rules: 'rules' },
  component_add: { kind: 'part', x: 'number', y: 'number', value: 'string', angle: 'angle', bx: 'number', by: 'number', boardAngle: 'angle', parameters: 'parameters' },
  component_set: { id: 'string', value: 'string', x: 'number', y: 'number', angle: 'angle', bx: 'number', by: 'number', boardAngle: 'angle', parameters: 'parameters' },
  component_bulk_set: { kind: 'part', ids: 'ids', value: 'string', parameters: 'parameters' },
  component_delete: { id: 'string' },
  wire_add: { a: 'string', b: 'string', name: 'string', points: 'points' },
  wire_set: { index: 'index', name: 'string', points: 'points' },
  wire_delete: { index: 'index' },
  track_add: { a: 'string', b: 'string', layer: 'layer', width: 'number', points: 'points' },
  track_set: { index: 'index', layer: 'layer', width: 'number', points: 'points' },
  track_delete: { index: 'index' },
  via_add: { x: 'number', y: 'number', anchor: 'string' },
  via_set: { id: 'string', x: 'number', y: 'number' },
  via_delete: { id: 'string' },
};
export const editRequired = {
  component_add: ['kind', 'x', 'y'],
  component_set: ['id'],
  component_delete: ['id'],
  wire_add: ['a', 'b'],
  wire_set: ['index'],
  wire_delete: ['index'],
  track_add: ['a', 'b', 'layer', 'width'],
  track_set: ['index'],
  track_delete: ['index'],
  via_add: ['x', 'y', 'anchor'],
  via_set: ['id'],
  via_delete: ['id'],
};

function editValue(type, value) {
  if (type === 'part') return typeof value === 'string' && Object.hasOwn(parts, value);
  if (type === 'layer') return value === 'F.Cu' || value === 'B.Cu';
  if (type === 'angle') return [0, 90, 180, 270].includes(value);
  if (type === 'index') return Number.isInteger(value) && value >= 0;
  if (type === 'parameters') return validParameters(value, true);
  if (type === 'ids') return Array.isArray(value) && value.length >= 1 && value.length <= 200
    && new Set(value).size === value.length && value.every(id => typeof id === 'string');
  if (type === 'number') return Number.isFinite(value);
  if (type === 'rules') return value && typeof value === 'object' && !Array.isArray(value);
  if (type === 'points') return Array.isArray(value) && value.length <= 16
    && value.every(p => p && Number.isFinite(p.x) && Number.isFinite(p.y) && Object.keys(p).length === 2);
  return typeof value === type;
}

function itemAt(list, index) {
  if (!list[index]) throw new Error('No object at index ' + index + '.');
  return list[index];
}
function itemId(list, id) {
  const item = list.find(entry => entry.id === id);
  if (!item) throw new Error('Unknown object ' + id + '.');
  return item;
}

function updateComponent(component, fields) {
  const { parameters, ...other } = fields;
  Object.assign(component, other);
  if (parameters) {
    const merged = { ...component.parameters, ...parameters };
    component.parameters = Object.fromEntries(Object.entries(merged).filter(([, value]) => value !== null));
  }
}

function performEdit(p, operation) {
  const { op, ...data } = operation;
  if (!Object.hasOwn(editFields, op)) throw new Error('Unknown edit operation.');
  const fields = editFields[op];
  for (const [key, value] of Object.entries(data)) {
    if (!Object.hasOwn(fields, key) || !editValue(fields[key], value)) throw new Error('Invalid ' + op + ' field ' + key + '.');
  }
  for (const key of editRequired[op] ?? []) {
    if (!Object.hasOwn(data, key)) throw new Error(op + ' needs ' + key + '.');
  }
  const { id, index, ...fieldsToSet } = data;
  switch (op) {
    case 'project_set':
      Object.assign(p, data);
      break;
    case 'component_add': {
      const c = addComponent(p, data.kind, data.x, data.y);
      updateComponent(c, data);
      return { id: c.id };
    }
    case 'component_set':
      updateComponent(itemId(p.components, id), fieldsToSet);
      break;
    case 'component_bulk_set': {
      const { kind, ids, ...patch } = data;
      if ((!kind && !ids) || (!Object.hasOwn(patch, 'value') && !patch.parameters)) {
        throw new Error('Bulk edits require a component selector and a value or parameter patch.');
      }
      if (ids) for (const ref of ids) itemId(p.components, ref);
      const selected = p.components.filter(c => (!kind || c.kind === kind) && (!ids || ids.includes(c.id)));
      if (!selected.length) throw new Error('No components match the bulk edit selector.');
      for (const component of selected) updateComponent(component, patch);
      return { ids: selected.map(c => c.id) };
    }
    case 'component_delete':
      itemId(p.components, id);
      deleteComponent(p, id);
      break;
    case 'wire_add':
      if (p.wires.some(w => (w.a === data.a && w.b === data.b) || (w.a === data.b && w.b === data.a))) {
        throw new Error('These pins already have a direct wire.');
      }
      p.wires.push({ name: '', points: [], ...data });
      return { index: p.wires.length - 1 };
    case 'wire_set':
      Object.assign(itemAt(p.wires, index), fieldsToSet);
      break;
    case 'wire_delete':
      itemAt(p.wires, index);
      p.wires.splice(index, 1);
      break;
    case 'track_add':
      p.traces.push({ points: [], ...data });
      return { index: p.traces.length - 1, verifyTrack: p.traces.at(-1) };
    case 'track_set':
      Object.assign(itemAt(p.traces, index), fieldsToSet);
      return { verifyTrack: p.traces[index] };
    case 'track_delete':
      itemAt(p.traces, index);
      p.traces.splice(index, 1);
      break;
    case 'via_add': {
      let next = 1;
      while (p.vias.some(via => via.id === '@V' + next)) next++;
      const via = { id: '@V' + next, ...data };
      p.vias.push(via);
      return { id: via.id, verifyVia: via };
    }
    case 'via_set':
      Object.assign(itemId(p.vias, id), fieldsToSet);
      break;
    case 'via_delete':
      itemId(p.vias, id);
      p.vias = p.vias.filter(via => via.id !== id);
      p.traces = p.traces.filter(t => t.a !== id && t.b !== id);
      break;
  }
  return {};
}

export function applyEdits(source, operations) {
  if (!Array.isArray(operations) || !operations.length || operations.length > 200) throw new Error('Provide 1–200 edit operations.');
  const p = clone(source);
  const results = [];
  const tracks = new Set();
  const vias = new Set();
  for (const [index, operation] of operations.entries()) {
    try {
      if (!operation || typeof operation !== 'object' || Array.isArray(operation)) throw new Error('Expected an edit object.');
      const { verifyTrack, verifyVia, ...result } = performEdit(p, operation);
      if (verifyTrack) tracks.add(verifyTrack);
      if (verifyVia) vias.add(verifyVia);
      results.push({ op: operation.op, ...result });
    } catch (error) {
      throw new Error('Operation ' + (index + 1) + '. ' + error.message);
    }
  }
  readProject(p);
  if (tracks.size || vias.size) {
    const circuit = netlist(p);
    for (const track of p.traces.filter(item => tracks.has(item))) {
      const points = tracePoints(p, track);
      if (!traceNet(p, circuit, track) || points.length < 2) {
        throw new Error('New or edited tracks must have length and connect the same schematic net.');
      }
    }
    for (const via of p.vias.filter(item => vias.has(item))) {
      if (!(endpointNet(p, circuit, via.id)?.pins.length > 1)) throw new Error('A new via requires a connected pad anchor.');
    }
  }
  return { project: p, results };
}

const objectEqual = (a, b) => JSON.stringify(a) === JSON.stringify(b);

export function describeChanges(before, after) {
  const byId = collection => Object.fromEntries(collection.map(item => [item.id, item]));
  const changes = (from, to) => ({
    added: Object.keys(to).filter(key => !Object.hasOwn(from, key)),
    removed: Object.keys(from).filter(key => !Object.hasOwn(to, key)),
    modified: Object.keys(to).filter(key => Object.hasOwn(from, key) && !objectEqual(from[key], to[key])),
  });
  return {
    settings: ['title', 'width', 'height', 'clearance', 'minWidth', 'rules'].filter(key => !objectEqual(before[key], after[key])),
    components: changes(byId(before.components), byId(after.components)),
    vias: changes(byId(before.vias), byId(after.vias)),
    wires: { before: before.wires.length, after: after.wires.length, changed: !objectEqual(before.wires, after.wires) },
    tracks: { before: before.traces.length, after: after.traces.length, changed: !objectEqual(before.traces, after.traces) },
  };
}
