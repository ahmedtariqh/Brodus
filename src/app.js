import { parts, partOf, pinNumbers, layers, pinKey, refPin, grid, clamp, clone, pointEqual, demoProject, emptyProject, addComponent, deleteComponent, readProject, netlist, boardChecks, boardEndpoint, endpointNet } from './model.js';
import { simulate, spice, waveformCsv } from './simulate.js';
import { bom, kicadBoard } from './export.js';
import { esc, drawSchematic, drawBoard, chart, sampleColor, layerColor } from './draw.js';
import { jobProfiles, makeJobFiles, planJob } from './jobs.js';
import { alertDefaults, coworkProposal, friendlyAlerts, optimizeTrace, validateCoworkEdits } from './cowork.js';
import { detectImport, importEditable } from './import.js';
import { captureReuse, deviceEntry, insertReuse, makeDevice, readReusePack, reusePack } from './reuse.js';
import { inspectKiCadLibrary } from './kicad-library.js';
import { calculateCost, costCsv, readQuotes } from './cost.js';

const $ = id => document.getElementById(id);
const storageKey = 'copperlab-project-v1';
let project = demoProject();
try {
  const saved = localStorage.getItem(storageKey);
  if (saved) project = readProject(JSON.parse(saved));
} catch { /* A fresh example is available when browser storage is unavailable. */ }
let circuit, checks;
let pointer = null;
const undo = [], redo = [];
const state = {
  view: 'schematic', tool: 'select', kind: 'R', layer: 'F.Cu', visible: { 'F.Cu': true, 'B.Cu': true },
  rats: true, routeWidth: .4, draft: null, cursor: null, selection: null, highlight: '',
  zoom: 1, pan: { x: 0, y: 0 }, viaArmed: false, result: null, curves: new Set(), phase: false,
  sim: { mode: 'tran', duration: .002, steps: 500, low: 10, high: 1e6 },
  jobText: JSON.stringify(jobProfiles.review, null, 2), jobResult: null,
  cowork: false, provider: false, pending: false, prompt: '', share: false, proposal: null, preview: false,
  alertPreferences: { ...alertDefaults }, alerts: [], native: null, notes: [],
  library: [], libraryName: '', librarySelected: null, reuseCopper: true, reusePick: null,
  deviceForm: { name: '', prefix: 'U', pins: 'IN\nOUT\nVCC\nGND', footprint: 'dip', spacing: 2.54, rowGap: 7.62 },
  cost: { boards: 1, currency: 'USD', dnp: '', allowAgent: false, quoteText: '[]', result: null, pending: false },
  pricingProviders: {}, viaLimit: 2, routeA: '', routeB: '',
  status: 'Example loaded. Switch to Simulation to inspect the pulse response.', bad: false,
};
try { Object.assign(state.alertPreferences, JSON.parse(localStorage.getItem('copperlab-alerts-v1') || '{}')); } catch {}
try {
  const library = localStorage.getItem('brodus-library-v1');
  if (library) state.library = readReusePack(JSON.parse(library));
} catch {}
const serverMode = location.protocol === 'http:' || location.protocol === 'https:';
const isCanvas = () => state.view === 'schematic' || state.view === 'board';

function persist() {
  try { localStorage.setItem(storageKey, JSON.stringify(project)); }
  catch { /* Explicit file save works when local storage is unavailable. */ }
}
function message(text, bad = false) {
  state.status = text;
  state.bad = bad;
  renderStatus();
}
function resetDraft() {
  state.draft = null;
  state.viaArmed = false;
}
function refresh() {
  circuit = netlist(project);
  checks = state.view === 'board' ? boardChecks(project, circuit) : null;
  state.alerts = friendlyAlerts(project, state.alertPreferences);
  render();
}
function edit(callback, notice) {
  const before = clone(project);
  const selection = state.selection;
  try {
    callback(project);
    readProject(project);
  } catch (error) {
    project = before;
    state.selection = selection;
    message(error.message, true);
    return false;
  }
  undo.push(before);
  if (undo.length > 60) undo.shift();
  redo.length = 0;
  state.result = null;
  state.jobResult = null;
  state.proposal = null;
  state.cost.result = null;
  state.librarySelected = null;
  state.preview = false;
  if (notice) message(notice);
  persist();
  refresh();
  return true;
}
function restore(from, to, notice) {
  if (!from.length) return;
  to.push(project);
  project = from.pop();
  state.selection = null;
  state.result = null;
  state.jobResult = null;
  state.proposal = null;
  state.cost.result = null;
  state.librarySelected = null;
  state.preview = false;
  resetDraft();
  persist();
  message(notice);
  refresh();
}
function replaceProject(next, notice) {
  resetDraft();
  state.selection = null;
  state.highlight = '';
  fit();
  edit(() => { project = next; }, notice);
}
function fit() {
  state.zoom = 1;
  state.pan = { x: 0, y: 0 };
}
function setTool(tool) {
  state.tool = tool;
  state.cursor = null;
  resetDraft();
  const descriptions = {
    select: 'Select or drag a component. Use the inspector to edit it.',
    place: 'Click the schematic to place ' + parts[state.kind].name.toLowerCase() + '.',
    wire: 'Click a pin, add optional bends, then click the destination pin.',
    route: 'Click a pad or via, add optional bends, then finish on the same net.',
    pan: 'Drag the canvas to pan.',
  };
  message(descriptions[tool]);
  render();
}

function button(label, attr, active = false, css = '') {
  return '<button ' + attr + (active ? ' aria-pressed="true"' : '') + (css ? ' class="' + css + '"' : '') + '>' + label + '</button>';
}
function input(label, field, value, options = '') {
  return '<label>' + label + '<input data-field="' + field + '" value="' + esc(value) + '" ' + options + '></label>';
}
function toolButton(label, tool) {
  return button(label, 'data-tool="' + tool + '" aria-pressed="' + (state.tool === tool) + '"');
}
function selectField(label, field, selected, values) {
  return '<label>' + label + '<select data-field="' + field + '">' + Object.entries(values).map(([value, caption]) =>
    '<option value="' + value + '"' + (selected === value ? ' selected' : '') + '>' + caption + '</option>').join('') + '</select></label>';
}
function renderLeft() {
  if (state.view === 'library' || state.view === 'cost') {
    $('left').innerHTML = state.view === 'library'
      ? '<section><h3>Reuse library</h3><p>Capture a block, make a device, or import a shared library.</p>'
        + button('Import library', 'data-action="reuse-open"', false, 'full')
        + button('Export library JSON', 'data-action="reuse-export"', false, 'full') + '</section>'
      : '<section><h3>Costing</h3><p>Set an MPN and optional Manufacturer in component parameters. Add quotes or fetch configured prices.</p>'
        + button('Download cost CSV', 'data-action="cost-csv"' + (state.cost.result ? '' : ' disabled'), false, 'full') + '</section>';
    return;
  }
  if (state.view === 'integrations') {
    $('left').innerHTML = '<section><h3>Import wizard</h3><button class="full primary" id="native-open">Choose a design file</button>'
      + '<p>Brodus and supported SPICE circuits open in the editor. Native CAD files keep their KiCad representation.</p></section>';
    return;
  }
  if (state.view === 'automation') {
    $('left').innerHTML = '<section><h3>Output profiles</h3>' + Object.keys(jobProfiles).map(name =>
      button(name[0].toUpperCase() + name.slice(1), 'data-job-profile="' + name + '"', false, 'full')).join('')
      + '</section><section><h3>Reusable jobs</h3><p>Edit a profile, then save it as JSON for the CLI or an MCP agent.</p>'
      + '<input id="job-file" type="file" accept=".json" hidden>'
      + button('Open job JSON', 'data-action="open-job"', false, 'full')
      + button('Save job JSON', 'data-action="save-job"', false, 'full') + '</section>';
    return;
  }
  const tools = '<section><h3>Canvas tools</h3><div class="tool-group">' + toolButton('Select', 'select')
    + toolButton('Pan', 'pan') + (state.view === 'board' ? toolButton('Route', 'route') : toolButton('Wire', 'wire')) + '</div></section>';
  if (state.view === 'schematic') {
    $('left').innerHTML = tools + '<section><h3>Component library</h3>' + Object.entries(parts).map(([kind, spec]) =>
      button('<span class="part-letter">' + kind + '</span><span>' + spec.name + '</span>',
        'data-kind="' + kind + '"', state.tool === 'place' && state.kind === kind, 'full component')).join('')
      + '<p class="subtle">Place a junction wherever three or more wires should meet. Crossing lines do not connect.</p></section>';
  }
  if (state.view === 'board') {
    $('left').innerHTML = tools + '<section><h3>Copper layers</h3>' + layers.map(layer =>
      button('<span class="layer-chip" style="background:' + layerColor[layer] + '"></span>' + layer,
        'data-layer="' + layer + '"', state.layer === layer, 'full')
      + '<label><span><input type="checkbox" data-field="show-' + layer + '"' + (state.visible[layer] ? ' checked' : '') + '> Show ' + layer + '</span></label>').join('')
      + '<label><span><input type="checkbox" data-field="rats"' + (state.rats ? ' checked' : '') + '> Show unrouted nets</span></label></section>'
      + '<section><h3>Routing</h3>' + input('Track width (mm)', 'routeWidth', state.routeWidth, 'type="number" min=".05" max="3" step=".05"')
      + button('Add via and switch layer', 'data-action="via"' + (state.draft ? '' : ' disabled'), state.viaArmed, 'full')
      + '<p class="subtle">Start on a pad, add bends, and finish on a pad of the same net. Use a via to change layers mid-route.</p></section>';
  }
  if (state.view === 'simulation') {
    const settings = state.sim;
    $('left').innerHTML = '<section><h3>Analysis setup</h3>'
      + selectField('Analysis', 'sim-mode', settings.mode, { tran: 'Transient', ac: 'AC sweep', op: 'DC operating point' })
      + (settings.mode === 'tran' ? input('Duration (s)', 'sim-duration', settings.duration, 'type="number" min="0" max="60" step="any"') : '')
      + (settings.mode === 'ac' ? input('Start (Hz)', 'sim-low', settings.low, 'type="number" min="0" step="any"')
        + input('Stop (Hz)', 'sim-high', settings.high, 'type="number" min="0" step="any"') : '')
      + (settings.mode !== 'op' ? input('Samples', 'sim-steps', settings.steps, 'type="number" min="2" max="2000"') : '')
      + button('Run analysis', 'data-action="run"', false, 'full primary')
      + '</section><section><h3>Solver</h3><p>Linear analog analysis runs locally. The pulse source uses a 1 ms period and fixed edge timing.</p>'
      + button('Download SPICE deck', 'data-action="spice"', false, 'full') + '</section>';
  }
}

function describeSelection() {
  const selection = state.selection;
  if (!selection) return '';
  const { id, type } = selection;
  if (type === 'component') {
    const c = project.components.find(item => item.id === id);
    const spec = partOf(c);
    return '<section><h3>Selection</h3><h2>' + c.id + ' · ' + spec.name + '</h2>'
      + (!'NG'.includes(c.kind) ? input('Value', 'component-value', c.value, 'maxlength="64"') : '')
      + (spec.footprint ? '<p>' + spec.footprint + '</p>' : '')
      + (spec.footprint ? input('Manufacturer part number', 'component-mpn', c.parameters?.MPN || c.parameters?.['Manufacturer Part Number'] || '', 'maxlength="160"')
        + input('Manufacturer', 'component-maker', c.parameters?.Manufacturer || '', 'maxlength="160"')
        + input('Other BOM parameters (JSON)', 'component-parameters', JSON.stringify(c.parameters ?? {})) : '')
      + (spec.pins >= 2 ? '<p>' + pinNumbers(c).map(pin => 'Pin ' + pin + ' · ' + esc(circuit.byPin.get(pinKey(c.id, pin)).name)).join('<br>') + '</p>' : '')
      + button('Rotate 90°', 'data-action="rotate"', false, 'full')
      + button('Delete component', 'data-action="delete"', false, 'full') + '</section>';
  }
  if (type === 'wire') {
    const wire = project.wires[id];
    return '<section><h3>Selection</h3><h2>Schematic wire</h2><p>' + wire.a + ' → ' + wire.b + '</p>'
      + input('Net label', 'wire-name', wire.name, 'maxlength="32"')
      + '<p class="subtle">Labels name physically connected nets.</p>' + button('Delete wire', 'data-action="delete"', false, 'full') + '</section>';
  }
  if (type === 'trace') {
    const trace = project.traces[id];
    return '<section><h3>Selection</h3><h2>Copper track</h2><p>' + trace.a + ' → ' + trace.b + '</p>'
      + selectField('Layer', 'trace-layer', trace.layer, { 'F.Cu': 'Front copper', 'B.Cu': 'Back copper' })
      + input('Width (mm)', 'trace-width', trace.width, 'type="number" min=".05" max="3" step=".05"')
      + button('Delete track', 'data-action="delete"', false, 'full') + '</section>';
  }
  return '<section><h3>Selection</h3><h2>Through via ' + esc(id) + '</h2><p>Net · '
    + esc(endpointNet(project, circuit, id)?.name ?? 'Unassigned') + '</p>'
    + button('Delete via and its tracks', 'data-action="delete"', false, 'full') + '</section>';
}
function renderRight() {
  if (state.cowork && isCanvas()) {
    renderCowork();
    return;
  }
  const board = state.view === 'board';
  const issues = board ? checks.issues : circuit.issues;
  const connectedNets = circuit.nets.filter(net => net.pins.length > 1);
  const projectFields = '<section><h3>Project</h3>' + input('Name', 'project-title', project.title, 'maxlength="100"')
    + (board ? '<div class="row">' + input('Width (mm)', 'board-width', project.width, 'type="number" min="10" max="200" step=".5"')
      + input('Height (mm)', 'board-height', project.height, 'type="number" min="10" max="200" step=".5"')
      + input('Clearance (mm)', 'board-clearance', project.clearance, 'type="number" min=".05" max="3" step=".05"')
      + input('Min. track (mm)', 'board-minWidth', project.minWidth, 'type="number" min=".05" max="3" step=".05"') + '</div>'
      + input('Net rules and keepouts (JSON)', 'board-rules', JSON.stringify(project.rules ?? {})) : '') + '</section>';
  $('right').innerHTML = (state.view === 'simulation' ? '' : describeSelection()) + projectFields
    + '<section><h3>' + (board ? 'PCB checks' : 'Electrical checks') + '</h3>'
    + (issues.length ? '<div class="list">' + issues.map(item => '<div class="issue ' + item.level + '">' + esc(item.text) + '</div>').join('') + '</div>'
      : '<p class="good">✓ No issues in current checks</p>') + '</section>'
    + '<section><h3>Nets · ' + connectedNets.length + '</h3><div class="list">' + connectedNets.map(net =>
      button('<span>' + esc(net.name) + '</span><span class="muted">' + net.pins.length + ' pins</span>',
        'data-net="' + esc(net.name) + '"', state.highlight === net.name, 'net')).join('') + '</div></section>'
    + '<section><h3>Outputs</h3>' + button('KiCad PCB', 'data-action="pcb"', false, 'full')
    + button('Bill of materials (CSV)', 'data-action="bom"', false, 'full')
    + button('SPICE netlist', 'data-action="spice"', false, 'full') + '</section>';
}
function renderToolbar() {
  if (state.view === 'library' || state.view === 'cost') {
    $('toolbar').innerHTML = '<span class="micro title">' + (state.view === 'library' ? 'REUSABLE DESIGN' : 'BOM COST ESTIMATE') + '</span>';
    return;
  }
  if (state.view === 'integrations') {
    $('toolbar').innerHTML = '<span class="micro title">DESIGN INTERCHANGE</span><span class="spacer"></span>'
      + button('Open design', 'id="native-toolbar-open"', false, 'primary');
    return;
  }
  if (state.view === 'automation') {
    $('toolbar').innerHTML = '<span class="micro title">OUTPUT JOBS</span><span class="spacer"></span>'
      + button('Preview job', 'data-action="plan-job"') + button('Generate outputs', 'data-action="run-job"', false, 'primary');
    return;
  }
  const sim = state.view === 'simulation';
  const title = { schematic: 'SCHEMATIC EDITOR', board: 'PCB EDITOR', simulation: 'SIMULATION BENCH' }[state.view];
  $('toolbar').innerHTML = '<span class="micro title">' + title + '</span><span class="spacer"></span>'
    + (sim ? button('Waveform CSV', 'data-action="csv"' + (state.result ? '' : ' disabled'))
      : button('Undo', 'data-action="undo"' + (undo.length ? '' : ' disabled')) + button('Redo', 'data-action="redo"' + (redo.length ? '' : ' disabled'))
      + button('−', 'data-action="out" aria-label="Zoom out"') + button('Fit · ' + Math.round(state.zoom * 100) + '%', 'data-action="fit" aria-label="Fit canvas"')
      + button('+', 'data-action="in" aria-label="Zoom in"') + button('Cowork' + (state.alerts.length ? ' · ' + state.alerts.length : ''),
        'data-action="cowork-toggle" class="desktop-cowork"', state.cowork));
}
function renderStatus() {
  const summary = state.view === 'board' ? (checks?.unrouted.length ?? 0) + ' UNROUTED'
    : state.view === 'schematic' ? project.components.length + ' SYMBOLS'
      : { automation: 'LOCAL OUTPUT JOBS', integrations: 'IMPORT WIZARD', simulation: 'LOCAL SOLVER', library: 'REUSE LIBRARY', cost: 'BOM COSTING' }[state.view];
  $('status').classList.toggle('bad', state.bad);
  $('status').innerHTML = '<span>' + esc(state.status) + '</span><span>' + summary + '</span>';
}
function viewBox() {
  const board = state.view === 'board';
  const shown = state.preview ? state.proposal?.draft ?? project : project;
  const points = board ? [] : shown.components.concat(shown.wires.flatMap(w => w.points));
  const x = board ? -6 : Math.min(0, ...points.map(point => point.x - 75));
  const y = board ? -6 : Math.min(0, ...points.map(point => point.y - 65));
  const w = board ? project.width + 12 : Math.max(800, ...points.map(point => point.x + 105)) - x;
  const h = board ? project.height + 12 : Math.max(500, ...points.map(point => point.y + 75)) - y;
  return {
    x: x + w * (1 - 1 / state.zoom) / 2 + state.pan.x,
    y: y + h * (1 - 1 / state.zoom) / 2 + state.pan.y,
    w: w / state.zoom, h: h / state.zoom,
  };
}
function renderDrawing() {
  if (!isCanvas()) return;
  const svg = $('drawing');
  const box = viewBox();
  svg.setAttribute('viewBox', [box.x, box.y, box.w, box.h].join(' '));
  svg.setAttribute('class', { place: 'placing', reuse: 'placing', wire: 'wiring', route: 'routing', pan: 'panning' }[state.tool] ?? '');
  const proposed = state.preview ? state.proposal?.draft : null;
  const shown = proposed ?? pointer?.preview ?? project;
  const shownCircuit = proposed ? state.proposal.circuit : circuit;
  const shownChecks = proposed && state.view === 'board' ? state.proposal.board : checks;
  svg.innerHTML = state.view === 'board' ? drawBoard(shown, state, shownCircuit, shownChecks, box) : drawSchematic(shown, state, shownCircuit, box);
  $('canvas-frame').classList.toggle('showing-proposal', Boolean(proposed));
  $('canvas-caption').textContent = proposed ? 'DRAFT PREVIEW · CURRENT DESIGN IS UNCHANGED'
    : state.view === 'board' ? 'PCB / MILLIMETRES' : 'SCHEMATIC / GRID SNAP';
}
function renderSimulation() {
  const result = state.result;
  if (!result) {
    $('results').innerHTML = '<div class="wave-card"><h2>Simulation bench</h2><p>Choose an analysis and run it to inspect the circuit.</p></div>';
    return;
  }
  if (result.mode === 'op') {
    $('results').innerHTML = '<div class="wave-card"><h2>DC operating point</h2><p>Node voltages relative to ground.</p>'
      + '<table class="values"><thead><tr><th>Net</th><th>Voltage (V)</th></tr></thead><tbody>'
      + result.series.map(curve => '<tr><td>' + esc(curve.name) + '</td><td>' + Number(curve.values[0].toPrecision(6)) + '</td></tr>').join('')
      + '</tbody></table></div>';
    return;
  }
  const ac = result.mode === 'ac';
  $('results').innerHTML = '<div class="wave-card"><h2>' + (ac ? 'AC frequency response' : 'Transient response') + '</h2><p>'
    + (ac ? 'Small-signal voltage relative to ground across a logarithmic sweep.' : 'Node voltage over time. Capacitors and inductors start with zero stored energy.')
    + '</p>' + chart(result, state.curves, state.phase) + '<div class="legend">' + result.series.map((curve, index) =>
      button('<span class="layer-chip" style="background:' + sampleColor(index) + '"></span>' + esc(curve.name),
        'data-curve="' + esc(curve.name) + '" aria-pressed="' + state.curves.has(curve.name) + '"')).join('')
    + (ac ? button(state.phase ? 'Show magnitude' : 'Show phase', 'data-action="phase"') : '') + '</div></div>';
}
function renderAutomation() {
  const result = state.jobResult;
  const plan = result?.plan;
  const files = Object.keys(result?.files ?? {});
  const prepared = plan?.variants.flatMap(variant => variant.outputs) ?? [];
  $('results').innerHTML = '<div class="wave-card"><h2>Output jobs</h2><p>Define the outputs, validation gate, and assembly variants for a repeatable run.</p>'
    + '<label for="job-spec" class="micro">JOB DEFINITION</label><textarea id="job-spec" rows="10" spellcheck="false">'
    + esc(state.jobText) + '</textarea></div>'
    + (plan ? '<div class="wave-card"><h2>' + (plan.ready ? 'Job preflight' : 'Job blocked') + '</h2><p>'
      + plan.checks.errors + ' errors · ' + plan.checks.warnings + ' warnings · ' + prepared.length + ' planned outputs</p>'
      + (plan.fabricationBlock ? '<p>' + esc(plan.fabricationBlock) + '</p>' : '')
      + (plan.needsKiCad ? '<p>Generate Gerbers, drill files, and a manifest with file checksums with the CLI or MCP.</p>' : '')
      + '<div class="list">' + prepared.map(path => '<div class="issue">' + esc(path) + '</div>').join('') + '</div></div>' : '')
    + (files.length ? '<div class="wave-card"><h2>Generated files</h2><div class="legend">'
      + files.map((path, i) => button(esc(path), 'data-job-artifact="' + i + '"')).join('') + '</div></div>' : '');
}
function render() {
  const simulation = state.view === 'simulation';
  const automation = state.view === 'automation';
  const integration = state.view === 'integrations';
  $('project-title').textContent = project.title || 'Untitled board';
  for (const tab of $('views').querySelectorAll('button')) tab.setAttribute('aria-pressed', String(tab.dataset.view === state.view));
  $('drawing').hidden = !isCanvas();
  $('results').hidden = isCanvas();
  $('results').setAttribute('aria-label', automation ? 'Output jobs' : integration ? 'Design imports' : state.view === 'library' ? 'Reuse library'
    : state.view === 'cost' ? 'BOM cost estimate' : 'Simulation results');
  $('canvas-caption').hidden = !isCanvas();
  document.querySelector('.workbench').classList.toggle('canvas-view', isCanvas());
  document.querySelector('.mobile-switches [data-action="cowork-toggle"]').textContent = 'Cowork' + (state.alerts.length ? ' · ' + state.alerts.length : '');
  $('canvas-caption').textContent = state.view === 'board' ? 'PCB / MILLIMETRES / 0.25 MM ROUTING GRID' : 'SCHEMATIC / GRID SNAP / SCROLL TO ZOOM';
  renderLeft();
  renderRight();
  renderToolbar();
  renderStatus();
  if (automation) renderAutomation();
  else if (simulation) renderSimulation();
  else if (integration) renderIntegrations();
  else if (state.view === 'library') renderReuse();
  else if (state.view === 'cost') renderCost();
  else renderDrawing();
}

function coordinates(event, snap = true) {
  const svg = $('drawing');
  const transform = svg.getScreenCTM();
  const pos = new DOMPoint(event.clientX, event.clientY).matrixTransform(transform.inverse());
  if (!snap) return pos;
  const step = state.view === 'board' ? .25 : 5;
  return { x: grid(pos.x, step), y: grid(pos.y, step) };
}
function selectionOf(target) {
  const data = target.closest('[data-component],[data-wire],[data-pin],[data-trace],[data-pad],[data-via]')?.dataset;
  if (!data) return null;
  if (data.component || data.pin || data.pad) return { type: 'component', id: data.component || refPin(data.pin || data.pad)[0] };
  if (data.via) return { type: 'via', id: data.via };
  if (data.trace !== undefined) return { type: 'trace', id: Number(data.trace) };
  return { type: 'wire', id: Number(data.wire) };
}
function rotateSelection() {
  if (state.selection?.type !== 'component') return;
  const key = state.view === 'board' ? 'boardAngle' : 'angle';
  edit(p => { const c = p.components.find(item => item.id === state.selection.id); c[key] = (c[key] + 90) % 360; }, 'Rotated ' + state.selection.id + '.');
}
function removeSelection() {
  if (!state.selection) return;
  const { type, id } = state.selection;
  state.selection = null;
  resetDraft();
  edit(p => {
    if (type === 'component') deleteComponent(p, id);
    if (type === 'wire') p.wires.splice(id, 1);
    if (type === 'trace') p.traces.splice(id, 1);
    if (type === 'via') {
      p.vias = p.vias.filter(v => v.id !== id);
      p.traces = p.traces.filter(t => t.a !== id && t.b !== id);
    }
  }, 'Deleted selected ' + type + '.');
}
function changeZoom(factor) {
  state.zoom = clamp(state.zoom * factor, .45, 5);
  renderToolbar();
  renderDrawing();
}
function addBend(pos) {
  if (state.draft.points.length >= 16) {
    message('Finish this connection before adding more bends.', true);
    return;
  }
  const points = state.draft.points;
  if (!points.length || !pointEqual(points.at(-1), pos)) points.push(pos);
}
function connectWire(key, pos) {
  if (!state.draft) {
    if (key) { state.draft = { a: key, points: [] }; message('Wire from ' + key + '. Choose a pin or add a bend.'); }
    else message('Start a wire on a pin or junction.', true);
  } else if (!key) addBend(pos);
  else if (key !== state.draft.a) {
    const wire = { ...state.draft, b: key, name: '' };
    if (project.wires.some(w => (w.a === wire.a && w.b === wire.b) || (w.a === wire.b && w.b === wire.a))) {
      message('These pins already have a direct wire.', true);
      return;
    }
    resetDraft();
    edit(p => p.wires.push(wire), 'Connected ' + wire.a + ' to ' + wire.b + '.');
  }
  renderDrawing();
}
function connectTrace(key, pos) {
  if (state.viaArmed) {
    if (key) { message('Place the via on an open board point.', true); return; }
    if (pos.x <= 0 || pos.y <= 0 || pos.x >= project.width || pos.y >= project.height) {
      message('Choose a location inside the board.', true);
      return;
    }
    const start = state.draft.a;
    const last = state.draft.points.at(-1) ?? boardEndpoint(project, start);
    if (pointEqual(last, pos)) { message('The via needs a route with physical length.', true); return; }
    const anchor = start.startsWith('@') ? project.vias.find(v => v.id === start).anchor : start;
    let index = 1;
    while (project.vias.some(v => v.id === '@V' + index)) index++;
    const id = '@V' + index;
    const trace = { ...state.draft, b: id, layer: state.layer, width: state.routeWidth };
    if (edit(p => { p.vias.push({ ...pos, id, anchor }); p.traces.push(trace); }, 'Via placed. Continue routing on the other layer.')) {
      state.layer = state.layer === 'F.Cu' ? 'B.Cu' : 'F.Cu';
      state.visible[state.layer] = true;
      state.draft = { a: id, points: [] };
      state.viaArmed = false;
      render();
    }
    return;
  }
  if (!state.draft) {
    if (!key) { message('Start a route on a pad or via.', true); return; }
    const net = endpointNet(project, circuit, key);
    if (!net || net.pins.length < 2) { message('Connect this pad to a schematic net first.', true); return; }
    state.draft = { a: key, points: [] };
    message('Routing ' + net.name + ' on ' + state.layer + '.');
    renderLeft();
  } else if (!key) addBend(pos);
  else if (key !== state.draft.a) {
    if (endpointNet(project, circuit, state.draft.a) !== endpointNet(project, circuit, key)) {
      message('Choose a pad or via on the same net.', true);
      return;
    }
    const trace = { ...state.draft, b: key, layer: state.layer, width: state.routeWidth };
    if (!trace.points.length && pointEqual(boardEndpoint(project, trace.a), boardEndpoint(project, key))) {
      message('This track has no physical length.', true);
      return;
    }
    resetDraft();
    edit(p => p.traces.push(trace), 'Track placed on ' + state.layer + '.');
  }
  renderDrawing();
}

const touchPan = new Map();
const touchMidpoint = () => {
  const touches = [...touchPan.values()];
  return {
    clientX: (touches[0].clientX + (touches[1]?.clientX ?? touches[0].clientX)) / 2,
    clientY: (touches[0].clientY + (touches[1]?.clientY ?? touches[0].clientY)) / 2,
    span: touches[1] ? Math.hypot(touches[0].clientX - touches[1].clientX, touches[0].clientY - touches[1].clientY) : 0,
  };
};
$('drawing').addEventListener('pointerdown', event => {
  if (event.pointerType !== 'touch' || state.tool !== 'pan') return;
  event.stopImmediatePropagation();
  if (touchPan.size >= 2) return;
  touchPan.set(event.pointerId, event);
  $('drawing').setPointerCapture(event.pointerId);
}, true);
$('drawing').addEventListener('pointermove', event => {
  if (!touchPan.has(event.pointerId)) return;
  event.stopImmediatePropagation();
  const prior = touchMidpoint();
  const anchor = coordinates(prior, false);
  touchPan.set(event.pointerId, event);
  const next = touchMidpoint();
  if (prior.span > 5 && next.span > 5) {
    state.zoom = clamp(state.zoom * next.span / prior.span, .45, 5);
    renderToolbar();
    const box = viewBox();
    $('drawing').setAttribute('viewBox', [box.x, box.y, box.w, box.h].join(' '));
  }
  const moved = coordinates(next, false);
  state.pan.x += anchor.x - moved.x;
  state.pan.y += anchor.y - moved.y;
  renderDrawing();
}, true);
for (const name of ['pointerup', 'pointercancel', 'lostpointercapture']) {
  $('drawing').addEventListener(name, event => {
    if (touchPan.delete(event.pointerId)) event.stopImmediatePropagation();
  }, true);
}

$('drawing').addEventListener('pointerdown', event => {
  if (state.preview && state.tool !== 'pan') {
    message('Hide the draft preview to edit the current design.');
    return;
  }
  if (event.button !== 0 || pointer) return;
  const pos = coordinates(event);
  if (state.tool === 'reuse' && state.reusePick) {
    try {
      const placed = insertReuse(project, state.reusePick, { point: pos, copper: state.reuseCopper });
      state.tool = 'select';
      state.reusePick = null;
      state.selection = { type: 'component', id: placed.refs[0] };
      edit(() => { project = placed.project; }, 'Placed ' + placed.refs.length + ' reusable component' + (placed.refs.length === 1 ? '' : 's') + '.');
    } catch (error) { message(error.message, true); }
    return;
  }
  const target = event.target;
  const data = target.dataset;
  if (state.tool === 'place') {
    edit(p => { const c = addComponent(p, state.kind, pos.x, pos.y); state.selection = { type: 'component', id: c.id }; }, 'Placed ' + parts[state.kind].name.toLowerCase() + '.');
  } else if (state.tool === 'wire') connectWire(data.pin, pos);
  else if (state.tool === 'route') connectTrace(data.pad || data.via, pos);
  else {
    const svg = $('drawing');
    pointer = {
      id: event.pointerId, x: event.clientX, y: event.clientY,
      inverse: svg.getScreenCTM().inverse(),
      selection: state.tool === 'select' ? selectionOf(target) : null,
      pan: { ...state.pan }, preview: null,
    };
    svg.setPointerCapture(event.pointerId);
  }
});
$('drawing').addEventListener('pointermove', event => {
  if (!pointer) {
    if (state.tool === 'place' || state.draft) {
      state.cursor = coordinates(event);
      renderDrawing();
    }
    return;
  }
  if (event.pointerId !== pointer.id || Math.hypot(event.clientX - pointer.x, event.clientY - pointer.y) < 3) return;
  const start = new DOMPoint(pointer.x, pointer.y).matrixTransform(pointer.inverse);
  const end = new DOMPoint(event.clientX, event.clientY).matrixTransform(pointer.inverse);
  const dx = end.x - start.x, dy = end.y - start.y;
  if (state.tool === 'pan') {
    state.pan = { x: pointer.pan.x - dx, y: pointer.pan.y - dy };
    renderDrawing();
  } else if (pointer.selection?.type === 'component') {
    const board = state.view === 'board';
    pointer.preview = clone(project);
    const c = pointer.preview.components.find(item => item.id === pointer.selection.id);
    if (board) {
      c.bx = clamp(grid(c.bx + dx, .25), 0, project.width);
      c.by = clamp(grid(c.by + dy, .25), 0, project.height);
    } else {
      c.x = clamp(grid(c.x + dx, 5), -2000, 2000);
      c.y = clamp(grid(c.y + dy, 5), -2000, 2000);
    }
    renderDrawing();
  }
});
$('drawing').addEventListener('pointerup', event => {
  if (pointer?.id !== event.pointerId) return;
  const gesture = pointer;
  pointer = null;
  if (state.tool !== 'select') return;
  state.selection = gesture.selection;
  if (gesture.preview) edit(() => { project = gesture.preview; }, 'Moved ' + gesture.selection.id + '.');
  else render();
});
$('drawing').addEventListener('pointercancel', () => { pointer = null; renderDrawing(); });
$('drawing').addEventListener('pointerleave', () => { state.cursor = null; renderDrawing(); });
$('drawing').addEventListener('wheel', event => {
  event.preventDefault();
  changeZoom(event.deltaY > 0 ? 1 / 1.18 : 1.18);
}, { passive: false });

function download(content, extension, type = 'text/plain') {
  const stem = project.title.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '') || 'copperlab';
  downloadNamed(content, stem + extension, type);
}
function downloadNamed(content, fileName, type = 'text/plain') {
  const url = URL.createObjectURL(new Blob([content], { type }));
  const link = document.createElement('a');
  link.href = url;
  link.download = fileName;
  document.body.appendChild(link);
  link.click();
  link.remove();
  setTimeout(() => URL.revokeObjectURL(url), 30000);
  message('Downloaded ' + fileName + '.');
}
function runBrowserJob(generate) {
  state.jobResult = null;
  try {
    const job = JSON.parse(state.jobText);
    const plan = planJob(project, job);
    state.jobResult = { plan };
    if (generate && plan.ready) state.jobResult = makeJobFiles(project, job);
    message(!plan.ready ? 'Output job blocked by design checks.' : generate
      ? (plan.needsKiCad ? 'Browser outputs ready. Run the job with the CLI or MCP for fabrication.' : 'Output job complete.')
      : 'Preflight complete.', !plan.ready);
  } catch (error) { message(error.message, true); }
  renderAutomation();
}
function runAnalysis() {
  try {
    state.result = simulate(project, state.sim);
    state.curves = new Set(state.result.series.slice(0, 6).map(curve => curve.name));
    state.phase = false;
    message('Analysis complete · ' + state.result.x.length + ' sample' + (state.result.x.length === 1 ? '' : 's') + '.');
  } catch (error) {
    state.result = null;
    message(error.message, true);
  }
  render();
}
function armVia() {
  if (state.tool !== 'route' || !state.draft) return;
  state.viaArmed = !state.viaArmed;
  message(state.viaArmed ? 'Click on the board to place the via.' : 'Continue the route.');
  renderLeft();
}
function action(name) {
  try {
    switch (name) {
      case 'undo': restore(undo, redo, 'Undid the last edit.'); break;
      case 'redo': restore(redo, undo, 'Redid the last edit.'); break;
      case 'rotate': rotateSelection(); break;
      case 'delete': removeSelection(); break;
      case 'fit': fit(); render(); break;
      case 'in': changeZoom(1.25); break;
      case 'out': changeZoom(.8); break;
      case 'via': armVia(); break;
      case 'run': runAnalysis(); break;
      case 'phase': state.phase = !state.phase; renderSimulation(); break;
      case 'pcb': download(kicadBoard(project), '.kicad_pcb'); break;
      case 'bom': download(bom(project), '-bom.csv', 'text/csv'); break;
      case 'spice': download(spice(project), '.cir'); break;
      case 'csv': if (state.result) download(waveformCsv(state.result), '-waveforms.csv', 'text/csv'); break;
      case 'plan-job': runBrowserJob(false); break;
      case 'run-job': runBrowserJob(true); break;
      case 'open-job': $('job-file').click(); break;
      case 'mobile-tools': toggleMobile('mobile-tools'); break;
      case 'mobile-inspector': state.cowork = false; renderRight(); toggleMobile('mobile-inspector'); break;
      case 'cowork-toggle':
        state.cowork = matchMedia('(max-width: 800px)').matches
          ? !state.cowork || !document.querySelector('.workbench').classList.contains('mobile-inspector')
          : !state.cowork;
        if (state.cowork) setMobile('mobile-inspector');
        else setMobile(null);
        renderRight();
        renderToolbar();
        break;
      case 'cowork-route': runCowork(false); break;
      case 'cowork-optimize': runCowork(false, state.selection?.id); break;
      case 'integration-current': exportCurrentToIntegration(); break;
      case 'reuse-open': $('file').click(); break;
      case 'reuse-export': downloadNamed(JSON.stringify(reusePack(state.library), null, 2), 'brodus-library.json', 'application/json'); break;
      case 'reuse-snippet': saveReuse('snippet'); break;
      case 'reuse-module': saveReuse('module'); break;
      case 'reuse-device': saveDevice(); break;
      case 'reuse-native': mergeReuse(state.native?.libraryEntries ?? []); state.view = 'library'; refresh(); break;
      case 'open-package-project': openPackageProject(); break;
      case 'cost-local': runCost(false); break;
      case 'cost-live': runCost(true); break;
      case 'cost-csv': if (state.cost.result) downloadNamed(costCsv(state.cost.result), 'brodus-bom-cost.csv', 'text/csv'); break;
      case 'cowork-ask': runCowork(true); break;
      case 'cowork-cancel': state.request?.abort(); break;
      case 'cowork-preview':
        state.preview = !state.preview;
        if (state.preview) setMobile(null);
        renderDrawing();
        renderRight();
        break;
      case 'cowork-apply': applyProposal(); break;
      case 'cowork-discard':
        state.proposal = null;
        state.preview = false;
        renderDrawing();
        renderRight();
        break;
      case 'save-job': {
        const { job } = planJob(project, JSON.parse(state.jobText));
        downloadNamed(JSON.stringify(job, null, 2) + '\n', job.name + '.job.json', 'application/json');
        break;
      }
    }
  } catch (error) { message(error.message, true); }
}

document.addEventListener('click', event => {
  const control = event.target.closest('button');
  if (!control) return;
  const data = control.dataset;
  if (control.id === 'new' || control.id === 'demo') {
    state.tool = 'select';
    const example = control.id === 'demo';
    replaceProject(example ? demoProject() : emptyProject(), example ? 'Example loaded.' : 'Created a blank project.');
  }
  if (control.id === 'open') $('file').click();
  if (control.id === 'native-open' || control.id === 'native-toolbar-open') $('file').click();
  if (control.id === 'save') download(JSON.stringify(project, null, 2) + '\n', '.copperlab.json', 'application/json');
  if (data.view && data.view !== state.view) {
    state.view = data.view;
    setMobile(null);
    state.tool = 'select';
    state.selection = null;
    state.cursor = null;
    resetDraft();
    fit();
    const notices = { board: 'Physical footprints are linked to the schematic nets.',
      schematic: 'Place parts or use the Wire tool to connect pins.', simulation: 'Configure an analysis, then select Run analysis.',
      automation: 'Choose a profile or edit the job definition, then preview the job.',
      integrations: 'Choose a design file to detect its format and open it.',
      library: 'Capture a reusable block or create a named device.', cost: 'Choose board quantity and calculate a BOM estimate.' };
    message(notices[data.view]);
    refresh();
  }
  if (data.tool) setTool(data.tool);
  if (data.kind) { state.kind = data.kind; setTool('place'); }
  if (data.layer) {
    if (state.draft && data.layer !== state.layer) { message('Finish this route or place a via to change layers.', true); return; }
    state.layer = data.layer;
    state.visible[data.layer] = true;
    render();
  }
  if (data.net !== undefined) { state.highlight = state.highlight === data.net ? '' : data.net; render(); }
  if (data.curve !== undefined) {
    if (state.curves.has(data.curve)) state.curves.delete(data.curve);
    else state.curves.add(data.curve);
    renderSimulation();
  }
  if (data.action) action(data.action);
  if (data.reusePlace) {
    state.reusePick = state.library.find(entry => entry.id === data.reusePlace);
    state.view = 'schematic';
    state.tool = 'reuse';
    state.selection = null;
    resetDraft();
    message('Tap or click the schematic to place ' + state.reusePick.name + '.');
    setMobile(null);
    refresh();
  }
  if (data.reuseRemove) {
    state.library = state.library.filter(entry => entry.id !== data.reuseRemove);
    saveLibrary();
    renderReuse();
  }
  if (data.jobProfile) {
    state.jobText = JSON.stringify(jobProfiles[data.jobProfile], null, 2);
    state.jobResult = null;
    renderAutomation();
  }
  if (data.jobArtifact !== undefined) {
    const [path, contents] = Object.entries(state.jobResult?.files ?? {})[Number(data.jobArtifact)] ?? [];
    if (path) downloadNamed(contents, path.replaceAll('/', '-'));
  }
});

document.addEventListener('input', event => {
  if (event.target.id === 'reuse-name') { state.libraryName = event.target.value; return; }
  if (event.target.id === 'quote-input') { state.cost.quoteText = event.target.value; return; }
  if (event.target.dataset.deviceField) { state.deviceForm[event.target.dataset.deviceField] = event.target.value; return; }
  if (event.target.id === 'cowork-prompt') { state.prompt = event.target.value; return; }
  if (event.target.id !== 'job-spec') return;
  state.jobText = event.target.value;
  state.jobResult = null;
  for (const card of $('results').querySelectorAll('.wave-card:not(:first-child)')) card.remove();
});
document.addEventListener('change', event => {
  if (event.target.id === 'job-file') {
    const file = event.target.files[0];
    if (file) openJobFile(file);
    return;
  }
  const field = event.target.dataset.field;
  if (!field) return;
  if (field === 'cowork-share') { state.share = event.target.checked; return; }
  if (field.startsWith('reuse-ref:')) {
    state.librarySelected ??= new Set(project.components.map(c => c.id));
    const ref = field.slice(10);
    if (event.target.checked) state.librarySelected.add(ref);
    else state.librarySelected.delete(ref);
    return;
  }
  if (field === 'reuse-copper') { state.reuseCopper = event.target.checked; return; }
  if (field.startsWith('cost-')) {
    const key = field.slice(5);
    state.cost[key] = key === 'allowAgent' ? event.target.checked : key === 'boards' ? number : value;
    return;
  }
  if (field === 'route-vias') { state.viaLimit = number; return; }
  if (field === 'route-a') { state.routeA = value.trim().toUpperCase(); return; }
  if (field === 'route-b') { state.routeB = value.trim().toUpperCase(); return; }
  if (field.startsWith('alert-')) {
    const key = field.slice(6);
    const value = key === 'stretch' ? Number(event.target.value) : event.target.checked;
    if (key !== 'stretch' || (value >= 1.1 && value <= 10)) state.alertPreferences[key] = value;
    try { localStorage.setItem('copperlab-alerts-v1', JSON.stringify(state.alertPreferences)); } catch {}
    state.alerts = friendlyAlerts(project, state.alertPreferences);
    document.querySelector('.mobile-switches [data-action="cowork-toggle"]').textContent = 'Cowork' + (state.alerts.length ? ' · ' + state.alerts.length : '');
    renderToolbar();
    renderCowork();
    if ($('alert-settings')) $('alert-settings').open = true;
    return;
  }
  const value = event.target.value;
  const number = value.trim() ? Number(value) : NaN;
  if (field.startsWith('show-')) {
    state.visible[field.slice(5)] = event.target.checked;
    renderDrawing();
    return;
  }
  if (field === 'rats') { state.rats = event.target.checked; renderDrawing(); return; }
  if (field === 'routeWidth') {
    if (!(number >= .05 && number <= 3)) { message('Track width must be 0.05–3 mm.', true); renderLeft(); return; }
    state.routeWidth = number;
    return;
  }
  if (field.startsWith('sim-')) {
    const key = field.slice(4);
    state.sim[key] = key === 'mode' ? value : number;
    state.result = null;
    if (key === 'mode') renderLeft();
    renderToolbar();
    renderSimulation();
    message('Analysis settings changed. Run the analysis to refresh the results.');
    return;
  }
  const id = state.selection?.id;
  const saved = edit(p => {
    if (field === 'project-title') p.title = value.trim();
    if (field.startsWith('board-')) p[field.slice(6)] = field === 'board-rules' ? JSON.parse(value.trim() || '{}') : number;
    if (field === 'wire-name') p.wires[id].name = value.trim();
    if (field === 'trace-layer') p.traces[id].layer = value;
    if (field === 'trace-width') p.traces[id].width = number;
    if (field === 'component-value') p.components.find(c => c.id === id).value = value.trim();
    if (field === 'component-parameters') p.components.find(c => c.id === id).parameters = JSON.parse(value.trim() || '{}');
    if (field === 'component-mpn' || field === 'component-maker') {
      const component = p.components.find(c => c.id === id);
      component.parameters ??= {};
      const key = field === 'component-mpn' ? 'MPN' : 'Manufacturer';
      if (field === 'component-mpn') delete component.parameters['Manufacturer Part Number'];
      if (value.trim()) component.parameters[key] = value.trim();
      else delete component.parameters[key];
    }
  }, 'Updated project.');
  if (!saved) renderRight();
});
async function openJobFile(file) {
  try {
    if (file.size > 100_000) throw new Error('Job definitions must be under 100 kB.');
    const text = await file.text();
    const { job } = planJob(project, JSON.parse(text));
    state.jobText = JSON.stringify(job, null, 2);
    state.jobResult = null;
    if (state.view === 'automation') render();
    message('Opened ' + file.name + '.');
  } catch (error) {
    if (state.view === 'automation') renderLeft();
    message(error.message, true);
  }
}
$('file').addEventListener('change', async event => {
  const file = event.target.files[0];
  event.target.value = '';
  if (file) openDesign(file);
});
document.addEventListener('keydown', event => {
  if (event.target.matches('input, select, textarea, [contenteditable]')) {
    if (event.key === 'Enter' && event.target.matches('input[data-field]:not([type="checkbox"])')) event.target.blur();
    return;
  }
  const key = event.key.toLowerCase();
  if (event.ctrlKey || event.metaKey) {
    if (key === 'z' || key === 'y') {
      event.preventDefault();
      action(key === 'y' || event.shiftKey ? 'redo' : 'undo');
    }
    return;
  }
  if (!isCanvas()) return;
  if (key === 'escape') setTool('select');
  if (key === 'delete' || key === 'backspace') { event.preventDefault(); removeSelection(); }
  if (key === 'r') rotateSelection();
  if (key === 'w') setTool(state.view === 'board' ? 'route' : 'wire');
  if (key === 'v') armVia();
});

function setMobile(panel) {
  const workbench = document.querySelector('.workbench');
  for (const name of ['mobile-tools', 'mobile-inspector']) workbench.classList.toggle(name, panel === name);
}
function toggleMobile(panel) {
  setMobile(document.querySelector('.workbench').classList.contains(panel) ? null : panel);
}
function renderCowork() {
  const proposal = state.proposal?.result;
  const alertRows = state.alerts.slice(0, 24).map(alert => '<div class="issue ' + esc(alert.severity)
    + '"><strong>' + esc(alert.title) + '</strong><p>' + esc(alert.detail) + '</p><p>' + esc(alert.action) + '</p></div>').join('');
  const pref = state.alertPreferences;
  $('right').innerHTML = '<section class="cowork-heading"><h2>Design coworker</h2><p>Sketch and route in a draft. Review the result before applying.</p>'
    + '<label for="cowork-prompt">Ask for a sketch or routing draft</label><textarea id="cowork-prompt" rows="4" maxlength="2000" placeholder="Sketch an RC low-pass filter…">'
    + esc(state.prompt) + '</textarea>'
    + '<label class="checkline"><input type="checkbox" data-field="cowork-share"' + (state.share ? ' checked' : '')
    + '> Share this design context with the configured model for this request</label>'
    + (state.provider ? '' : '<p>Live sketching needs a model configured on the local server. Routing and alerts work offline.</p>')
    + button('Ask model', 'data-action="cowork-ask"' + (!state.provider || state.pending ? ' disabled' : ''), false, 'full primary')
    + button('Preview unrouted nets', 'data-action="cowork-route"' + (state.pending ? ' disabled' : ''), false, 'full')
    + (state.view === 'board' && state.selection?.type === 'trace'
      ? button('Shorten selected trace', 'data-action="cowork-optimize"' + (state.pending ? ' disabled' : ''), false, 'full') : '')
    + '<details><summary>Advanced routing</summary>'
    + input('Start pad (optional)', 'route-a', state.routeA, 'placeholder="J1:1"')
    + input('End pad (optional)', 'route-b', state.routeB, 'placeholder="R1:1"')
    + input('Max vias per connection', 'route-vias', state.viaLimit, 'type="number" min="0" max="3"')
    + '<p>Leave both pads blank to route the board. Set vias to zero for single-layer connections.</p></details>'
    + (state.pending ? button('Cancel request', 'data-action="cowork-cancel"', false, 'full') : '')
    + '</section>'
    + (proposal ? '<section><h3>Draft for review</h3><p>' + esc(proposal.summary) + '</p><p>' + proposal.operations.length
      + ' edits · ' + proposal.unrouted + ' unrouted after draft</p>'
      + (proposal.operations.length ? '<ol class="draft-list">' + proposal.operations.map(op => '<li>' + esc(op.op.replaceAll('_', ' ')
        + (op.kind ? ' · ' + op.kind + ' ' + (op.value ?? '') : op.op === 'via_add' ? ' · ' + op.x + ', ' + op.y
          : op.op === 'track_delete' ? ' · #' + (op.index + 1) : ' · ' + op.a + ' → ' + op.b)
        + (op.layer ? ' · ' + op.layer : '')) + '</li>').join('') + '</ol>' : '')
      + proposal.skipped.map(item => '<p>' + esc(item.a + ' → ' + item.b + '. ' + item.reason) + '</p>').join('')
      + (proposal.operations.length ? button(state.preview ? 'Hide draft on canvas' : 'View draft on canvas', 'data-action="cowork-preview"', false, 'full')
        + button('Apply reviewed edits', 'data-action="cowork-apply"', false, 'full primary') : '')
      + button('Discard draft', 'data-action="cowork-discard"', false, 'full') + '</section>' : '')
    + '<section><h3>Design alerts</h3><details id="alert-settings"><summary>Alert preferences</summary>'
    + Object.keys(alertDefaults).filter(key => key !== 'stretch').map(key => '<label class="checkline"><input type="checkbox" data-field="alert-'
      + key + '"' + (pref[key] ? ' checked' : '') + '> ' + key[0].toUpperCase() + key.slice(1) + '</label>').join('')
    + input('Detour ratio', 'alert-stretch', pref.stretch, 'type="number" min="1.1" max="10" step=".1"')
    + '<p>Preferences affect suggestions. Project rules still apply.</p></details>'
    + (alertRows ? '<div class="list">' + alertRows + '</div>' : '<p class="good">No alerts in the selected categories.</p>') + '</section>';
}

async function readDraftResponse(response) {
  if (!response.ok) throw new Error((await response.json()).error || 'The cowork request failed.');
  const reader = response.body.getReader();
  const decoder = new TextDecoder();
  let buffer = '', result;
  while (true) {
    const { done, value } = await reader.read();
    if (done) break;
    buffer += decoder.decode(value, { stream: true });
    const lines = buffer.split('\n');
    buffer = lines.pop();
    for (const line of lines) {
      const event = JSON.parse(line);
      if (event.status) message(event.status);
      if (event.error) throw new Error(event.error);
      if (event.result) result = event.result;
    }
  }
  if (!result) throw new Error('The model connection closed before a draft arrived.');
  return result;
}

async function runCowork(live, track) {
  if (state.pending) return;
  if (live && (!state.share || !state.prompt.trim())) {
    message('Enter a request and enable sharing for this model call.', true);
    return;
  }
  state.proposal = null;
  state.preview = false;
  renderDrawing();
  state.pending = true;
  const base = JSON.stringify(project);
  const snapshot = JSON.parse(base);
  const request = new AbortController();
  state.request = request;
  renderCowork();
  try {
    let result;
    if (live) {
      const args = { project: snapshot, prompt: state.prompt, share: state.share };
      state.share = false;
      message('Sending the approved design context to the model…');
      result = await readDraftResponse(await fetch('/api/cowork', { method: 'POST', signal: request.signal,
        headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(args) }));
    } else {
      message('Searching for clearance-safe paths…');
      await new Promise(resolve => setTimeout(resolve, 0));
      request.signal.throwIfAborted();
      if (Boolean(state.routeA) !== Boolean(state.routeB)) throw new Error('Provide both pads for a single connection.');
      result = track !== undefined ? optimizeTrace(snapshot, track, { maxVias: state.viaLimit })
        : coworkProposal(snapshot, { route: true, layer: state.layer, width: state.routeWidth, maxVias: state.viaLimit,
        routes: state.routeA ? [{ a: state.routeA, b: state.routeB }] : undefined,
        summary: 'Clearance-checked routes for the current unrouted nets.' }, state.alertPreferences);
    }
    if (base !== JSON.stringify(project)) throw new Error('The design changed while drafting. Request a fresh proposal.');
    const { after } = validateCoworkEdits(project, result.operations, result.optimized);
    const draftCircuit = netlist(after);
    state.proposal = { base, result, draft: after, circuit: draftCircuit, board: boardChecks(after, draftCircuit) };
    message(result.operations.length ? 'Draft ready to inspect and approve.' : 'No edits proposed. Review the draft notes.');
  } catch (error) { message(request.signal.aborted ? 'Draft request cancelled.' : error.message, !request.signal.aborted); }
  finally {
    state.pending = false;
    state.request = null;
    if (state.cowork && isCanvas()) renderCowork();
  }
}

function applyProposal() {
  const proposal = state.proposal;
  if (!proposal?.result.operations.length) return;
  if (proposal.base !== JSON.stringify(project)) throw new Error('The design changed. Request a fresh proposal.');
  const { after } = validateCoworkEdits(project, proposal.result.operations, proposal.result.optimized);
  resetDraft();
  state.selection = null;
  edit(() => { project = after; }, 'Applied the reviewed draft. Undo is available.');
}

function renderIntegrations() {
  const result = state.native;
  const preview = result?.artifacts.find(file => file.name === 'preview.svg');
  $('results').innerHTML = '<div class="wave-card"><h2>Import a design</h2><p>Choose a file or drop it here. Brodus identifies the format and shows the available outputs.</p>'
    + '<div class="import-drop" id="import-drop"><strong>Drop one design file</strong><span>Project ZIP, native libraries, JSON, SPICE, KiCad, Altium PcbDoc, or EAGLE BRD</span></div>'
    + (serverMode ? '' : '<p>Start the local Brodus server to convert native CAD formats. Editable JSON and supported SPICE files open offline.</p>')
    + (serverMode ? '<p>Use KiCad to generate an MCAD envelope and manufacturing interchange file for your current board.</p>'
      + button('Generate for current PCB', 'data-action="integration-current"') : '')
    + '</div>'
    + (state.notes.length ? '<div class="wave-card"><h2>Import notes</h2>' + state.notes.map(note => '<p>' + esc(note) + '</p>').join('') + '</div>' : '')
    + (result ? '<div class="wave-card"><h2>' + esc(result.source) + '</h2><p>' + esc(result.format) + ' · KiCad '
      + esc(result.kicad ?? 'package intake') + ' · ' + result.findings + ' reported findings</p>'
      + (result.libraryEntries?.length ? button('Add ' + result.libraryEntries.length + ' compatible entries to library', 'data-action="reuse-native"') : '')
      + (result.artifacts.some(file => file.name === 'editable-project.json') ? button('Open editable project', 'data-action="open-package-project"', false, 'primary') : '')
      + (preview ? '<img class="native-preview" alt="KiCad PCB preview" src="' + esc(preview.url) + '">' : '')
      + result.notes.map(note => '<p>' + esc(note) + '</p>').join('')
      + '<div class="legend">' + result.artifacts.map(file => '<a class="artifact-link" download href="' + esc(file.url) + '">' + esc(file.name) + '</a>').join('')
      + '</div></div>' : '');
}
function fileBase64(file) {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(reader.result.split(',')[1]);
    reader.onerror = () => reject(new Error('Could not read the design file.'));
    reader.readAsDataURL(file);
  });
}
async function submitNative(filename, data) {
  const response = await fetch('/api/import', { method: 'POST', headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ filename, data }) });
  const result = await response.json();
  if (!response.ok) throw new Error(result.error ?? 'Native import failed.');
  state.native = result;
  if (state.view === 'integrations') renderIntegrations();
  message('Native processing complete. Review the checks and download the outputs.');
}
async function openPackageProject() {
  try {
    const file = state.native?.artifacts.find(item => item.name === 'editable-project.json');
    if (!file) return;
    const response = await fetch(file.url);
    if (!response.ok) throw new Error('The imported project is no longer available.');
    const { project: next } = importEditable(file.name, await response.text());
    state.view = 'schematic';
    state.tool = 'select';
    replaceProject(next, 'Opened the complete editable project from the package.');
  } catch (error) { message(error.message, true); }
}
async function exportCurrentToIntegration() {
  if (state.importing) return;
  state.importing = true;
  try {
    const board = kicadBoard(project);
    message('Generating native outputs for the current PCB…');
    await submitNative('copperlab.kicad_pcb', await fileBase64(new Blob([board])));
  } catch (error) { message(error.message, true); }
  finally { state.importing = false; }
}
async function openDesign(file) {
  if (state.importing) { message('Another import is running.'); return; }
  state.importing = true;
  try {
    if (file.size > 8 * 1024 * 1024) throw new Error('Choose a design file up to 8 MiB.');
    const header = await file.slice(0, 8192).text();
    if (/\.(kicad_sym|kicad_mod)$/i.test(file.name)) {
      const library = inspectKiCadLibrary(file.name, await file.text());
      mergeReuse(library.entries);
      state.notes = [...library.notes, ...library.index.filter(item => !item.editable).slice(0, 20).map(item => item.name + '. ' + item.reason)];
      state.view = 'library';
      message('Imported ' + library.entries.length + ' editable device entries. Your original library remains available.');
      refresh();
      return;
    }
    const format = detectImport(file.name, header);
    if (format === 'copperlab' || format === 'spice') {
      if (file.size > 2_000_000) throw new Error('Editable project files must be under 2 MB.');
      const text = await file.text();
      if (format === 'copperlab' && JSON.parse(text).format === 'brodus-library') {
        mergeReuse(readReusePack(JSON.parse(text)));
        state.view = 'library';
        refresh();
        return;
      }
      const { project: next, notes } = importEditable(file.name, text);
      state.notes = notes;
      state.native = null;
      state.view = 'schematic';
      state.tool = 'select';
      setMobile(null);
      replaceProject(next, 'Opened ' + file.name + '. ' + (notes.length ? 'Import notes are in Integrations.' : ''));
      return;
    }
    state.view = 'integrations';
    state.native = null;
    state.notes = [];
    refresh();
    if (format === 'unsupported' && !/\.(zip|schlib|pcblib|intlib|prjpcb|kicad_pro)$/i.test(file.name)) throw new Error('Unsupported file format. See the formats in Integrations.');
    if (!serverMode) throw new Error('Start the local server for native CAD conversions.');
    message('Checking and converting ' + file.name + '…');
    await submitNative(file.name, await fileBase64(file));
  } catch (error) { message(error.message, true); }
  finally { state.importing = false; }
}

$('results').addEventListener('dragover', event => {
  if (state.view === 'integrations') event.preventDefault();
});
$('results').addEventListener('drop', event => {
  if (state.view !== 'integrations') return;
  event.preventDefault();
  if (event.dataTransfer.files.length !== 1) { message('Drop one design file at a time.', true); return; }
  openDesign(event.dataTransfer.files[0]);
});

if (serverMode) fetch('/api/status').then(response => response.ok ? response.json() : null).then(info => {
  state.provider = Boolean(info?.llm);
  state.pricingProviders = info?.pricing ?? {};
  if (state.cowork && isCanvas()) renderCowork();
}).catch(() => {});


function saveLibrary() {
  try { localStorage.setItem('brodus-library-v1', JSON.stringify(reusePack(state.library))); }
  catch { message('Local library storage is full. Export the library JSON to keep these entries.', true); }
}

function mergeReuse(entries) {
  const known = new Set(state.library.map(item => item.id));
  const fresh = entries.filter(item => !known.has(item.id));
  if (state.library.length + fresh.length > 150) throw new Error('The local library supports 150 entries. Export and remove entries before importing more.');
  state.library = state.library.concat(fresh);
  saveLibrary();
}

function renderReuse() {
  const form = state.deviceForm;
  const deviceInput = (label, key, settings = '') => '<label>' + label + '<input data-device-field="' + key + '" value="' + esc(form[key]) + '" ' + settings + '></label>';
  const captures = project.components.map(c => '<label class="checkline"><input type="checkbox" data-field="reuse-ref:' + c.id + '"'
    + (!state.librarySelected || state.librarySelected.has(c.id) ? ' checked' : '') + '> ' + c.id + ' · ' + esc(partOf(c).name) + '</label>').join('');
  const entries = state.library.map(item => '<article class="reuse-tile"><div><span class="micro">' + esc(item.kind.toUpperCase()) + '</span><h3>' + esc(item.name) + '</h3>'
    + '<p>' + (item.kind === 'device' ? item.device.pins.length + ' pins · ' + (item.device.pins[0].pad ? 'Through-hole' : 'Symbol only')
      : item.design.components.length + ' components · ' + item.design.traces.length + ' tracks' + (item.kind === 'module' ? ' · ' + item.ports.length + ' ports' : '')) + '</p></div>'
    + '<div class="legend">' + button('Place', 'data-reuse-place="' + esc(item.id) + '"', false, 'primary')
    + button('Remove', 'data-reuse-remove="' + esc(item.id) + '"') + '</div></article>').join('');
  $('results').innerHTML = '<div class="wave-card"><h2>Reusable design library</h2><p>Capture a circuit once, then place a fresh copy on any project.</p>'
    + '<div class="reuse-grid">' + (entries || '<p>No entries yet. Capture a block or create your first device below.</p>') + '</div></div>'
    + '<div class="wave-card work-form"><h2>Capture from this design</h2><p>Snippets save a selection. Modules also remember their exposed pins.</p>'
    + '<label>Library name<input id="reuse-name" maxlength="80" placeholder="RC filter stage" value="' + esc(state.libraryName) + '"></label>'
    + '<details><summary>Choose components (' + project.components.length + ' available)</summary><div class="capture-list">' + captures + '</div></details>'
    + '<label class="checkline"><input type="checkbox" data-field="reuse-copper"' + (state.reuseCopper ? ' checked' : '') + '> Include internal PCB routing</label>'
    + '<div class="legend">' + button('Save snippet', 'data-action="reuse-snippet"') + button('Save module', 'data-action="reuse-module"', false, 'primary') + '</div></div>'
    + '<div class="wave-card work-form"><h2>Create a device</h2><p>Name the pins in numerical order and select a footprint preset.</p>'
    + deviceInput('Device name', 'name', 'placeholder="My sensor" maxlength="64"')
    + deviceInput('Reference prefix', 'prefix', 'maxlength="1"')
    + '<label>Pin names, one per line<textarea rows="4" data-device-field="pins">' + esc(form.pins) + '</textarea></label>'
    + '<label>Footprint<select data-device-field="footprint">' + Object.entries({ dip: 'Through-hole DIP', header: 'Single-row header', symbol: 'Symbol only' })
      .map(([value, label]) => '<option value="' + value + '"' + (value === form.footprint ? ' selected' : '') + '>' + label + '</option>').join('') + '</select></label>'
    + '<div class="form-columns">' + deviceInput('Pin spacing (mm)', 'spacing', 'type="number" min=".2" step=".01"')
    + deviceInput('Row spacing (mm)', 'rowGap', 'type="number" min=".2" step=".01"') + '</div>'
    + button('Create device', 'data-action="reuse-device"', false, 'primary') + '</div>'
    + (state.notes.length ? '<div class="wave-card"><h2>Import notes</h2>' + state.notes.map(note => '<p>' + esc(note) + '</p>').join('') + '</div>' : '');
}
function saveReuse(kind) {
  const entry = captureReuse(project, { kind, name: state.libraryName || project.title,
    ids: [...(state.librarySelected ?? new Set(project.components.map(c => c.id)))], copper: state.reuseCopper });
  mergeReuse([entry]);
  state.libraryName = '';
  renderReuse();
  message('Saved ' + entry.name + ' as a ' + kind + '.');
}
function saveDevice() {
  const form = state.deviceForm;
  const pins = form.pins.split(/\r?\n/).map(item => item.trim()).filter(Boolean);
  const entry = deviceEntry(makeDevice(form.name, form.prefix, pins, form.footprint, Number(form.spacing), Number(form.rowGap)));
  mergeReuse([entry]);
  state.deviceForm.name = '';
  renderReuse();
  message('Created ' + entry.name + ' with ' + entry.device.pins.length + ' pins.');
}
function renderCost() {
  const stateCost = state.cost, result = stateCost.result;
  const rows = result?.lines.map(line => '<tr><td>' + esc(line.refs.join(', ')) + '</td><td>' + esc(line.mpn || 'Add MPN')
    + '</td><td>' + line.required + '</td><td>' + (line.order ?? '—') + '</td><td>'
    + (line.status === 'priced' ? esc(line.total + ' ' + result.currency) : 'Unpriced') + '</td><td>'
    + (line.url ? '<a href="' + esc(line.url) + '" target="_blank" rel="noopener noreferrer">' + esc(line.supplier) + '</a>'
      + '<br><small>' + esc(line.observedAt) + (line.availabilityKnown ? '' : ' · stock unconfirmed') + '</small>' : '—') + '</td></tr>').join('');
  $('results').innerHTML = '<div class="wave-card work-form"><h2>BOM cost estimate</h2><p>Group parts by MPN and estimate the order quantity using available price breaks.</p>'
    + '<div class="form-columns">' + input('Boards', 'cost-boards', stateCost.boards, 'type="number" min="1" max="10000"')
    + input('Currency', 'cost-currency', stateCost.currency, 'maxlength="3"') + '</div>'
    + input('Do not populate', 'cost-dnp', stateCost.dnp, 'placeholder="C1, J2"')
    + '<details><summary>Imported or agent quotes (JSON)</summary><textarea rows="5" id="quote-input">' + esc(stateCost.quoteText) + '</textarea></details>'
    + (state.pricingProviders.agent ? '<label class="checkline"><input type="checkbox" data-field="cost-allowAgent"' + (stateCost.allowAgent ? ' checked' : '')
      + '> Send unmatched MPNs to the configured agent quote bridge</label>' : '')
    + '<div class="legend">' + button('Calculate from quotes', 'data-action="cost-local"' + (stateCost.pending ? ' disabled' : ''), false, 'primary')
    + (state.pricingProviders.mouser || state.pricingProviders.agent ? button('Refresh provider prices', 'data-action="cost-live"' + (stateCost.pending ? ' disabled' : '')) : '')
    + (result ? button('Download CSV', 'data-action="cost-csv"') : '') + '</div></div>'
    + (result ? '<div class="wave-card"><h2>' + esc(result.subtotal + ' ' + result.currency) + ' · ' + (result.complete ? 'Parts subtotal' : 'Partial parts subtotal')
      + '</h2><p>' + result.missing + ' unpriced lines · Shipping, tax, and exchange rates are excluded.</p>'
      + (result.notices ?? []).map(notice => '<p>' + esc(notice) + '</p>').join('')
      + '<div class="table-scroll"><table class="values"><thead><tr><th>Refs</th><th>MPN</th><th>Need</th><th>Order</th><th>Cost</th><th>Source</th></tr></thead><tbody>'
      + rows + '</tbody></table></div></div>' : '');
}
async function runCost(live) {
  const current = state.cost;
  if (current.pending) return;
  const base = JSON.stringify(project);
  try {
    const quotes = readQuotes(JSON.parse(current.quoteText));
    const options = { boards: current.boards, currency: current.currency.trim().toUpperCase(),
      dnp: current.dnp.toUpperCase().split(/[\s,]+/).filter(Boolean), allowAgent: current.allowAgent };
    if (live) {
      current.pending = true;
      current.allowAgent = false;
      renderCost();
      message('Looking up BOM prices…');
      const response = await fetch('/api/prices', { method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ project: JSON.parse(base), options, quotes }) });
      const result = await response.json();
      if (!response.ok) throw new Error(result.error || 'Pricing request failed.');
      if (base !== JSON.stringify(project)) throw new Error('The design changed. Recalculate the BOM.');
      current.result = result;
    } else current.result = calculateCost(project, quotes, options);
    message(current.result.complete ? 'BOM parts cost calculated.' : 'Estimate available. Review the unpriced lines.');
  } catch (error) { message(error.message, true); }
  finally {
    current.pending = false;
    if (state.view === 'cost') { renderCost(); renderLeft(); }
  }
}

refresh();
