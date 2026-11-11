import test from 'node:test';
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { once } from 'node:events';
import { fileURLToPath } from 'node:url';
import { modernVersion } from '../src/node/protocol.js';

const entry = fileURLToPath(new URL('../scripts/mcp.mjs', import.meta.url));
const meta = { 'io.modelcontextprotocol/protocolVersion': modernVersion };

async function start(t, args = [], env = process.env) {
  const root = await mkdtemp(join(tmpdir(), 'copperlab-mcp-test-'));
  const child = spawn(process.execPath, [entry, '--workspace', root, ...args], { stdio: 'pipe', env });
  const finished = once(child, 'exit');
  t.after(async () => { child.kill(); await finished; await rm(root, { recursive: true, force: true }); });
  return child;
}
async function stdioClient(t, modern) {
  const child = await start(t);
  const messages = createInterface({ input: child.stdout });
  const replies = new Map();
  messages.on('line', line => {
    const message = JSON.parse(line);
    replies.get(message.id)?.(message);
  });
  let id = 0;
  return (method, params = {}) => new Promise(resolve => {
    const next = ++id;
    replies.set(next, message => { replies.delete(next); resolve(message); });
    child.stdin.write(JSON.stringify({ jsonrpc: '2.0', id: next, method,
      params: modern ? { ...params, _meta: meta } : params }) + '\n');
  });
}
const unpack = result => result.structuredContent ?? JSON.parse(result.content[0].text);
const call = async (rpc, name, args = {}) => {
  const reply = await rpc('tools/call', { name, arguments: args });
  assert.ok(!reply.error, JSON.stringify(reply));
  assert.ok(!reply.result.isError, reply.result.content[0].text);
  return unpack(reply.result);
};

test('modern stdio MCP drives creation, design edits, analysis, release, artifact and restore', { timeout: 15000 }, async t => {
  const rpc = await stdioClient(t, true);
  const discovery = (await rpc('server/discover')).result;
  assert.equal(discovery.resultType, 'complete');
  assert.ok(discovery.supportedVersions.includes(modernVersion));
  assert.equal(discovery._meta['io.modelcontextprotocol/serverInfo'].name, 'brodus');
  const definitions = (await rpc('tools/list')).result.tools;
  assert.equal(definitions.length, 36);
  const { projectId, revision } = await call(rpc, 'project_create', { template: 'demo' });
  const data = { projectId, baseRevision: revision, operations: [{ op: 'component_set', id: 'R1', value: '2k' }] };
  const preview = await call(rpc, 'changes_preview', data);
  assert.deepEqual(preview.changes.components.modified, ['R1']);
  assert.equal((await call(rpc, 'project_get', { projectId })).revision, 1);
  const applied = await call(rpc, 'changes_apply', data);
  assert.equal(applied.revision, 2);
  const stale = await rpc('tools/call', { name: 'changes_apply', arguments: data });
  assert.equal(stale.result.isError, true);
  assert.match(stale.result.content[0].text, /Revision conflict/);
  const inspected = await call(rpc, 'design_inspect', { projectId, filter: { ids: ['R1'] } });
  assert.equal(inspected.components[0].value, '2k');
  assert.equal(inspected.components[0].pins[0].net, 'IN');
  const sim = await call(rpc, 'design_simulate', { projectId, nets: ['OUT'], settings: { mode: 'ac', steps: 12 } });
  assert.equal(sim.series[0].phase.length, 12);
  const output = await call(rpc, 'design_export', { projectId, format: 'pcb' });
  assert.match(output.contents, /^\(kicad_pcb/);
  const { releaseId } = await call(rpc, 'job_run', { projectId, revision: 2, job: 'review' });
  const artifact = await call(rpc, 'artifact_read', { projectId, releaseId, path: 'bom.csv' });
  assert.match(Buffer.from(artifact.data, 'base64').toString(), /"R1","2k"/);
  const restored = await call(rpc, 'project_restore', { projectId, baseRevision: 2, revision: 1 });
  assert.equal(restored.revision, 3);
  assert.equal(restored.project.components.find(c => c.id === 'R1').value, '1k');
  const gap = await call(rpc, 'changes_apply', { projectId, baseRevision: 3, operations: [{ op: 'track_delete', index: 0 }] });
  const draft = await call(rpc, 'cowork_route', { projectId, revision: gap.revision });
  assert.equal(draft.operations.length, 1);
  assert.equal((await call(rpc, 'project_get', { projectId })).revision, gap.revision);
  const cowork = await call(rpc, 'cowork_apply', { projectId, baseRevision: gap.revision, reviewed: true, operations: draft.operations });
  assert.equal(cowork.checks.unrouted.length, 0);
  const formats = await call(rpc, 'integration_catalog');
  assert.ok(formats.formats['altium-board']);
  const device = await call(rpc, 'reuse_device', { name: 'Test device', prefix: 'U', pins: ['IO', 'GND'], footprint: 'symbol' });
  const blank = await call(rpc, 'project_create', { template: 'blank' });
  const placement = { projectId: blank.projectId, baseRevision: 1, entryId: device.id, point: { x: 200, y: 200 } };
  const previewReuse = await call(rpc, 'reuse_insert', placement);
  assert.equal(previewReuse.project.components[0].device.pins[0].name, 'IO');
  assert.equal((await call(rpc, 'project_get', { projectId: blank.projectId })).revision, 1);
  const savedReuse = await call(rpc, 'reuse_insert', { ...placement, apply: true });
  assert.equal(savedReuse.revision, 2);
  const costs = await call(rpc, 'bom_cost', { projectId, options: { boards: 10 } });
  assert.equal(costs.complete, false);
  assert.equal(costs.lines[0].required, 10);
  const invalid = await rpc('tools/call', { name: 'design_check', arguments: { projectId, kicad: 'yes' } });
  assert.equal(invalid.error.code, -32602);
});

test('legacy stdio MCP negotiates a session and provides text for older clients', { timeout: 10000 }, async t => {
  const rpc = await stdioClient(t, false);
  assert.equal((await rpc('tools/list')).error.code, -32000);
  const hello = await rpc('initialize', { protocolVersion: '2024-11-05', capabilities: {}, clientInfo: { name: 'test', version: '1' } });
  assert.equal(hello.result.protocolVersion, '2024-11-05');
  const catalog = await rpc('tools/call', { name: 'catalog', arguments: {} });
  assert.equal(catalog.result.structuredContent, undefined);
  assert.ok(unpack(catalog.result).parts.R);
});

test('Streamable HTTP accepts modern MCP and checks auth, Origin, and version headers', { timeout: 10000 }, async t => {
  const { createServer } = await import('node:net');
  const reservation = createServer();
  reservation.listen(0, '127.0.0.1');
  try { await once(reservation, 'listening'); }
  catch (error) {
    if (['EPERM', 'EACCES'].includes(error.code)) return t.skip('Loopback TCP unavailable');
    throw error;
  }
  const { port } = reservation.address();
  await new Promise(resolve => reservation.close(resolve));
  const token = 'local-testing-token-123456789012345678901234567890';
  const child = await start(t, ['--http-port', String(port)], { ...process.env, COPPERLAB_MCP_TOKEN: token });
  const [stderr] = await once(child.stderr, 'data');
  assert.match(stderr.toString(), /listening/);
  const endpoint = 'http://127.0.0.1:' + port + '/mcp';
  const headers = { 'Content-Type': 'application/json', Accept: 'application/json, text/event-stream', Authorization: 'Bearer ' + token };
  const request = (method, args = {}, extra = {}) => fetch(endpoint, { method: 'POST',
    headers: { ...headers, 'MCP-Protocol-Version': modernVersion, 'Mcp-Method': method, ...extra },
    body: JSON.stringify({ jsonrpc: '2.0', id: 1, method, params: { ...args, _meta: meta } }) });
  assert.equal((await request('server/discover', {}, { Authorization: 'Bearer wrong' })).status, 401);
  assert.equal((await request('server/discover', {}, { Origin: 'https://example.org' })).status, 403);
  assert.equal((await request('server/discover', {}, { 'Mcp-Method': 'tools/list' })).status, 400);
  const discovery = await request('server/discover');
  assert.equal(discovery.status, 200);
  assert.ok((await discovery.json()).result.supportedVersions.includes(modernVersion));
  const catalog = await request('tools/call', { name: 'catalog' }, { 'Mcp-Name': 'catalog' });
  assert.equal(catalog.status, 200);
  assert.ok((await catalog.json()).result.structuredContent.parts.R);
});
