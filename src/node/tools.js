import { applyEdits, describeChanges, editFields, editRequired } from '../edits.js';
import { randomUUID } from 'node:crypto';
import { join } from 'node:path';
import { boardEndpoint, demoProject, emptyProject, netlist, parts, partOf, pinKey, schPin } from '../model.js';
import { designChecks, designNets, jobOutputs, jobProfiles, makeJobFiles, planJob } from '../jobs.js';
import { simulate } from '../simulate.js';
import { checkWithKiCad } from './output.js';
import { coworkProposal, friendlyAlerts, optimizeTrace, validateCoworkEdits } from '../cowork.js';
import { kicadBoard } from '../export.js';
import { askCowork, llmConfigured } from './llm.js';
import { integrationFormats, readIntegrationArtifact, runImport } from './integrations.js';
import { captureReuse, deviceEntry, insertReuse, makeDevice, readReusePack, reusePack } from '../reuse.js';
import { ReuseStore } from './reuse-store.js';
import { bomDemand, calculateCost } from '../cost.js';
import { priceBom } from './prices.js';

const object = (properties = {}, required = []) => ({ type: 'object', properties, required, additionalProperties: false });
const string = (maxLength = 120) => ({ type: 'string', maxLength });
const number = { type: 'number' };
const integer = (minimum = 1, maximum = Number.MAX_SAFE_INTEGER) => ({ type: 'integer', minimum, maximum });
const list = (items, maxItems, minItems = 0) => ({ type: 'array', items, minItems, maxItems });
const choice = (...values) => ({ enum: values });
const looseObject = { type: 'object' };
const id = { type: 'string', pattern: '^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$' };
const simulation = object({ mode: choice('op', 'tran', 'ac'), duration: number, steps: integer(2, 2000), low: number, high: number });
const jobName = { type: 'string', pattern: '^[a-z0-9][a-z0-9_-]{0,63}$' };
const jobSchema = { oneOf: [choice(...Object.keys(jobProfiles)), object({
  name: jobName,
  gate: choice('report', 'errors', 'warnings'),
  outputs: list(choice(...Object.keys(jobOutputs)), Object.keys(jobOutputs).length, 1),
  simulation,
  variants: list(object({ name: jobName, values: looseObject, dnp: list(string(12), 200) }, ['name']), 12, 1),
}, ['name', 'outputs'])] };
const fieldSchemas = {
  string: string(100), number, part: choice(...Object.keys(parts)), layer: choice('F.Cu', 'B.Cu'),
  parameters: looseObject, rules: looseObject, ids: list(string(12), 200, 1),
  angle: choice(0, 90, 180, 270), index: integer(0), points: list(object({ x: number, y: number }, ['x', 'y']), 16),
};
const editSchema = { oneOf: Object.entries(editFields).map(([op, fields]) =>
  object({ op: choice(op), ...Object.fromEntries(Object.entries(fields).map(([name, type]) => [name, fieldSchemas[type]])) },
    ['op', ...(editRequired[op] ?? [])])) };
const selector = { projectId: id, revision: integer() };
const selectorRequired = ['projectId'];
const withBase = { projectId: id, baseRevision: integer() };
const baseRequired = ['projectId', 'baseRevision'];
const withRelease = { projectId: id, releaseId: id };
const releaseRequired = ['projectId', 'releaseId'];
const editArgs = object({ ...withBase, operations: list(editSchema, 200, 1), reason: string(200) }, [...baseRequired, 'operations']);
const formats = Object.keys(jobOutputs).filter(format => format !== 'gerbers');
const simpleReason = 'Update design';

export function validate(schema, value, path = 'arguments') {
  if (schema.oneOf) {
    const matching = schema.oneOf.find(rule => !rule.properties?.op || rule.properties.op.enum.includes(value?.op));
    if (matching?.properties?.op) return validate(matching, value, path);
    for (const variant of schema.oneOf) {
      try { validate(variant, value, path); return; } catch {}
    }
    throw new Error(path + ' does not match a supported schema.');
  }
  if (schema.enum && !schema.enum.includes(value)) throw new Error(path + ' must be one of ' + schema.enum.join(', ') + '.');
  if (schema.type === 'object') {
    if (!value || typeof value !== 'object' || Array.isArray(value)) throw new Error(path + ' must be an object.');
    for (const key of schema.required ?? []) if (!Object.hasOwn(value, key)) throw new Error(path + '.' + key + ' is required.');
    for (const [key, child] of Object.entries(value)) {
      const known = schema.properties && Object.hasOwn(schema.properties, key);
      if (!known && schema.additionalProperties === false) throw new Error(path + '.' + key + ' is unsupported.');
      if (known) validate(schema.properties[key], child, path + '.' + key);
    }
  }
  if (schema.type === 'array') {
    if (!Array.isArray(value) || value.length < schema.minItems || value.length > schema.maxItems) throw new Error(path + ' has an invalid length.');
    for (const [index, item] of value.entries()) validate(schema.items, item, path + '[' + index + ']');
  }
  if (schema.type === 'string' && (typeof value !== 'string' || value.length > (schema.maxLength ?? Infinity)
    || (schema.pattern && !new RegExp(schema.pattern).test(value)))) throw new Error(path + ' is an invalid string.');
  if (schema.type === 'integer' && (!Number.isSafeInteger(value) || value < schema.minimum || value > schema.maximum)) {
    throw new Error(path + ' is an integer outside its allowed range.');
  }
  if (schema.type === 'number' && (!Number.isFinite(value) || value < (schema.minimum ?? -Infinity)
    || value > (schema.maximum ?? Infinity))) throw new Error(path + ' must be a finite number within its allowed range.');
}

function inspect(project, filter) {
  const circuit = netlist(project);
  const components = project.components
    .filter(c => (!filter?.kind || c.kind === filter.kind) && (!filter?.ids || filter.ids.includes(c.id)))
    .map(c => ({
      ...c,
      footprint: partOf(c).footprint ?? null,
      pins: Array.from({ length: partOf(c).pins }, (_, i) => {
        const key = pinKey(c.id, i + 1);
        return { id: key, net: circuit.byPin.get(key).name, schematic: schPin(c, i + 1), pad: boardEndpoint(project, key) ?? null };
      }),
    }));
  return { title: project.title, board: { width: project.width, height: project.height, clearance: project.clearance, minWidth: project.minWidth },
    components, wires: project.wires.map((wire, index) => ({ index, ...wire })),
    tracks: project.traces.map((trace, index) => ({ index, ...trace })), vias: project.vias, nets: designNets(project) };
}

export function toolRegistry(store) {
  const tools = new Map();
  function add(name, description, inputSchema, handler, mutates = false) {
    const annotations = { readOnlyHint: !mutates, destructiveHint: false, idempotentHint: !mutates, openWorldHint: false };
    tools.set(name, { definition: { name, description, inputSchema, annotations }, handler });
  }
  const get = args => store.get(args.projectId, args.revision);
  const base = async args => {
    const revision = await store.get(args.projectId);
    if (revision.revision !== args.baseRevision) throw new Error('Revision conflict. Current revision is ' + revision.revision + '.');
    return revision.project;
  };
  add('catalog', 'List supported parts, built-in output profiles, and export formats.', object(), () =>
    ({ parts, jobProfiles, jobOutputs, editOperations: Object.keys(editFields) }));
  add('project_list', 'List saved projects and their current revisions.', object(), async () => ({ projects: await store.list() }));
  add('project_create', 'Create a blank Brodus project or a copy of the routed RC example.', object({ title: string(100), template: choice('blank', 'demo') }),
    args => {
      const project = args.template === 'demo' ? demoProject() : emptyProject();
      if (args.title !== undefined) project.title = args.title;
      return store.create(project, 'Created project');
    }, true);
  add('project_import', 'Import a schema-1 Brodus JSON document into a new project.', object({ project: looseObject }, ['project']),
    args => store.create(args.project, 'Imported project'), true);
  add('project_get', 'Get the editor-compatible project JSON at a specific revision, or at the head.',
    object(selector, selectorRequired), get);
  add('project_history', 'List recent immutable design revisions, newest first.', object({ projectId: id, limit: integer(1, 100) }, ['projectId']),
    async args => ({ revisions: await store.history(args.projectId, args.limit) }));
  add('project_diff', 'Compare two saved revisions and summarize schematic and PCB changes.',
    object({ projectId: id, fromRevision: integer(), toRevision: integer() }, ['projectId', 'fromRevision', 'toRevision']), async args => {
      const [from, to] = await Promise.all([store.get(args.projectId, args.fromRevision), store.get(args.projectId, args.toRevision)]);
      return { fromRevision: from.revision, toRevision: to.revision, changes: describeChanges(from.project, to.project) };
    });
  add('project_replace', 'Replace the current design with an editor project JSON. Requires the current revision and preserves all earlier revisions.',
    object({ ...withBase, project: looseObject, reason: string(200) }, [...baseRequired, 'project']),
    args => store.commit(args.projectId, args.baseRevision, args.project, args.reason ?? 'Imported editor changes'), true);
  add('project_restore', 'Copy an earlier design into a new revision. Requires the current revision.',
    object({ ...withBase, revision: integer(), reason: string(200) }, [...baseRequired, 'revision']),
    async args => store.commit(args.projectId, args.baseRevision, (await get(args)).project, args.reason ?? 'Restored revision ' + args.revision), true);
  add('design_inspect', 'Inspect components, pin coordinates, pads, nets, wires, tracks, vias, and board settings. Components can be filtered.',
    object({ ...selector, filter: object({ kind: choice(...Object.keys(parts), 'D'), ids: list(string(12), 200) }) }, selectorRequired),
    async args => { const selected = await get(args); return { revision: selected.revision, ...inspect(selected.project, args.filter) }; });
  add('design_check', 'Run Brodus electrical and PCB checks, optionally including an independent KiCad DRC report.',
    object({ ...selector, kicad: choice(true, false) }, selectorRequired), async (args, signal) => {
      const selected = await get(args);
      const report = { revision: selected.revision, ...designChecks(selected.project) };
      if (args.kicad) report.kicad = await checkWithKiCad(selected.project, signal);
      return report;
    });
  add('changes_preview', 'Preview a typed engineering change order and report checks without saving. Indices are zero-based and refer to the state at each step.',
    editArgs, async args => {
      const before = await base(args);
      const after = applyEdits(before, args.operations);
      return { baseRevision: args.baseRevision, changes: describeChanges(before, after.project), results: after.results, checks: designChecks(after.project) };
    });
  add('changes_apply', 'Apply a typed change order atomically as a new revision. Use changes_preview to review it first.',
    editArgs, async args => {
      const before = await base(args);
      const after = applyEdits(before, args.operations);
      const saved = await store.commit(args.projectId, args.baseRevision, after.project, args.reason ?? simpleReason);
      return { projectId: saved.projectId, revision: saved.revision, changes: describeChanges(before, after.project), results: after.results };
    }, true);
  add('design_simulate', 'Run the local linear analog solver and return voltage samples for operating point, transient, or AC analysis.',
    object({ ...selector, settings: simulation, nets: list(string(100), 200) }, selectorRequired), async args => {
      const selected = await get(args);
      const result = simulate(selected.project, args.settings);
      if (args.nets) {
        const names = new Set(result.series.map(curve => curve.name));
        for (const net of args.nets) if (!names.has(net)) throw new Error('Unknown simulated net ' + net + '.');
        result.series = result.series.filter(curve => args.nets.includes(curve.name));
      }
      return { revision: selected.revision, ...result };
    });
  add('design_export', 'Return an editor project, BOM, placement, checks, netlist, KiCad board, SVG, SPICE deck, or waveform CSV as text.',
    object({ ...selector, format: choice(...formats), settings: simulation }, [...selectorRequired, 'format']), async args => {
      const selected = await get(args);
      const fileName = jobOutputs[args.format];
      const { files } = makeJobFiles(selected.project, { name: 'export', outputs: [args.format], simulation: args.settings });
      return { revision: selected.revision, fileName, contents: files[fileName] };
    });
  add('job_plan', 'Preflight a named or custom output job, including variants, check gate, expected paths, and KiCad requirement.',
    object({ ...selector, job: jobSchema }, [...selectorRequired, 'job']),
    async args => { const selected = await get(args); return { revision: selected.revision, ...planJob(selected.project, args.job) }; });
  add('job_run', 'Generate an immutable release for the selected revision. Returns a manifest with file hashes. Gerbers require the local KiCad CLI.',
    object({ ...selector, job: jobSchema }, ['projectId', 'revision', 'job']),
    (args, signal) => store.release(args.projectId, args.revision, args.job, signal), true);
  add('release_list', 'List completed releases for a project.', object({ projectId: id }, ['projectId']),
    async args => ({ releases: await store.listReleases(args.projectId) }));
  add('release_get', 'Get a completed release manifest with source revision, checks, variants, paths, and SHA-256 hashes.',
    object(withRelease, releaseRequired), args => store.getRelease(args.projectId, args.releaseId));
  add('artifact_read', 'Read a release artifact as base64 in byte chunks. Use nextOffset until it is null.',
    object({ ...withRelease, path: string(256), offset: integer(0), length: integer(1, 65536) }, [...releaseRequired, 'path']),
    args => store.artifact(args.projectId, args.releaseId, args.path, args.offset, args.length));
  add('design_alerts', 'Explain electrical, routing, layout and efficiency findings. Preferences affect the advice only.',
    object({ ...selector, preferences: object({
      electrical: choice(true, false), routing: choice(true, false), layout: choice(true, false),
      efficiency: choice(true, false), stretch: { type: 'number', minimum: 1.1, maximum: 10 },
    }) }, selectorRequired), async args => {
      const selected = await get(args);
      return { revision: selected.revision, alerts: friendlyAlerts(selected.project, args.preferences) };
    });
  add('cowork_route', 'Propose clearance-checked routes on a snapshot for human review. Existing tracks and project rules are preserved.',
    object({ ...selector, layer: choice('F.Cu', 'B.Cu'), width: number, maxVias: integer(0, 3),
      routes: list(object({ a: string(20), b: string(20) }, ['a', 'b']), 12, 1),
    }, selectorRequired), async args => {
      const selected = await get(args);
      return { baseRevision: selected.revision, ...coworkProposal(selected.project, {
        route: true, routes: args.routes, layer: args.layer, width: args.width, maxVias: args.maxVias,
      }) };
    });
  add('cowork_ask', 'Ask the configured model to draft a sketch or route request. Use share=true only when the user authorizes sending design context to the provider.',
    object({ ...selector, prompt: string(2000), share: choice(true) }, [...selectorRequired, 'prompt', 'share']), async (args, signal) => {
      const selected = await get(args);
      return { baseRevision: selected.revision, ...await askCowork(selected.project, args.prompt, args.share, signal) };
    });
  add('cowork_optimize_track', 'Preview a shorter replacement for a selected track while preserving its endpoints and project checks.',
    object({ ...selector, index: integer(0, 349), maxVias: integer(0, 3) }, [...selectorRequired, 'index']), async args => {
      const selected = await get(args);
      return { baseRevision: selected.revision, ...optimizeTrace(selected.project, args.index, args) };
    });
  add('cowork_apply', 'Apply a human-reviewed cowork batch. Rechecks connectivity, layout rules, and base revision before committing.',
    object({ ...withBase, operations: list(editSchema, 80, 1), reviewed: choice(true), optimized: choice(true) }, [...baseRequired, 'operations', 'reviewed']), async args => {
      const before = await base(args);
      const { after, changes, checks } = validateCoworkEdits(before, args.operations, args.optimized);
      const saved = await store.commit(args.projectId, args.baseRevision, after, 'Applied reviewed cowork draft');
      return { projectId: saved.projectId, revision: saved.revision, changes, checks };
    }, true);
  const imports = join(store.root, 'imports');
  add('integration_catalog', 'List auto-detected design file formats, native outputs, and local LLM availability.', object(), () =>
    ({ formats: integrationFormats, llmConfigured: llmConfigured() }));
  add('integration_import', 'Open a trusted design upload by filename and base64 contents. Editable imports create a project. Native imports return artifacts.',
    object({ filename: string(200), data: string(2_800_000) }, ['filename', 'data']), async (args, signal) => {
      if (!/^[A-Za-z0-9+/]*={0,2}$/.test(args.data)) throw new Error('Invalid file encoding.');
      const importId = randomUUID();
      const imported = await runImport(args.filename, Buffer.from(args.data, 'base64'), join(imports, importId), signal);
      if (imported.project) return { ...await store.create(imported.project, 'Imported ' + imported.format), notes: imported.notes };
      return { importId, ...imported };
    }, true);
  add('integration_board', 'Generate KiCad DRC, SVG, STEP board envelope, and IPC-2581 files for a Brodus revision.',
    object(selector, selectorRequired), async (args, signal) => {
      const selected = await get(args);
      const importId = randomUUID();
      const result = await runImport('copperlab.kicad_pcb', Buffer.from(kicadBoard(selected.project)), join(imports, importId), signal);
      return { importId, revision: selected.revision, ...result };
    }, true);
  add('integration_artifact_read', 'Read a native CAD import artifact in base64 byte chunks.',
    object({ importId: id, name: string(100), offset: integer(0), length: integer(1, 65536) }, ['importId', 'name']),
    args => readIntegrationArtifact(imports, args.importId, args.name, args.offset, args.length));
  const reusable = new ReuseStore(store.root);
  const reuseId = { type: 'string', pattern: '^[a-z0-9-]{1,64}$' };
  add('reuse_library', 'List reusable snippets, modules and devices as a portable library pack.', object(),
    async () => reusePack(await reusable.list()));
  add('reuse_capture', 'Capture selected components, internal wires, and optional copper from a project revision. Modules record boundary ports.',
    object({ ...selector, kind: choice('snippet', 'module'), name: string(80), ids: list(string(8), 200, 1),
      copper: choice(true, false) }, [...selectorRequired, 'kind', 'name', 'ids']), async args => {
      const selected = await get(args);
      return reusable.add(captureReuse(selected.project, args));
    }, true);
  add('reuse_device', 'Create a device from a named pin list and DIP, header or symbol preset. A custom device object can specify circular plated pad geometry.',
    object({ name: string(64), prefix: string(1), pins: list(string(40), 32, 1),
      footprint: choice('dip', 'header', 'symbol'), spacing: number, rowGap: number, device: looseObject }), async args => {
      if (!args.device && (!args.name || !args.prefix || !args.pins)) throw new Error('Provide a custom device or a name, prefix and pin list.');
      return reusable.add(deviceEntry(args.device ?? makeDevice(args.name, args.prefix, args.pins, args.footprint, args.spacing, args.rowGap)));
    }, true);
  add('reuse_import', 'Add entries from a portable Brodus library pack. Entries with the same ID and content can be reimported.',
    object({ library: looseObject }, ['library']), async args => {
      const entries = readReusePack(args.library);
      const saved = [];
      for (const entry of entries) saved.push(await reusable.add(entry));
      return { count: saved.length, ids: saved.map(entry => entry.id) };
    }, true);
  add('reuse_insert', 'Place a reusable entry against an exact base revision. Omit apply to preview the resulting project and port mapping.',
    object({ ...withBase, entryId: reuseId, point: object({ x: number, y: number }, ['x', 'y']),
      copper: choice(true, false), apply: choice(true, false) }, [...baseRequired, 'entryId']), async args => {
      const before = await base(args);
      const placed = insertReuse(before, await reusable.get(args.entryId), args);
      if (!args.apply) return { baseRevision: args.baseRevision, ...placed };
      const saved = await store.commit(args.projectId, args.baseRevision, placed.project, 'Placed reusable entry ' + args.entryId);
      return { revision: saved.revision, refs: placed.refs, ports: placed.ports };
    }, true);
  const costOptions = object({ boards: integer(1, 10000), currency: { type: 'string', pattern: '^[A-Z]{3}$' },
    dnp: list(string(8), 200), allowAgent: choice(true, false) });
  add('bom_demand', 'Group fitted components by exact MPN and list required order quantities for supplier research.',
    object({ ...selector, options: costOptions }, selectorRequired), async args => {
      const selected = await get(args);
      return { revision: selected.revision, ...bomDemand(selected.project, args.options) };
    });
  add('bom_cost', 'Calculate BOM costs from sourced price breaks. Set live=true to query configured providers. Enable allowAgent only after the user authorizes sending unmatched MPNs.',
    object({ ...selector, options: costOptions, quotes: list(looseObject, 600), live: choice(true, false) }, selectorRequired),
    async (args, signal) => {
      const selected = await get(args);
      const result = args.live ? await priceBom(selected.project, args.options, args.quotes, signal)
        : calculateCost(selected.project, args.quotes, args.options);
      return { revision: selected.revision, ...result };
    });
  return tools;
}
