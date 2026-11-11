import { createServer } from 'node:http';
import { timingSafeEqual } from 'node:crypto';
import { mkdir } from 'node:fs/promises';
import { resolve } from 'node:path';
import { parseArgs } from 'node:util';
import { ProjectStore } from '../src/node/store.js';
import { toolRegistry } from '../src/node/tools.js';
import { legacyVersions, maxMessageBytes, modernVersion, protocol, requestVersion, rpcError, unsupportedVersion } from '../src/node/protocol.js';

async function start() {
  const { values } = parseArgs({ options: { workspace: { type: 'string' }, 'http-port': { type: 'string' }, help: { type: 'boolean' } } });
  if (values.help) {
    console.error('Usage: node scripts/mcp.mjs --workspace <directory> [--http-port <port>]');
    return;
  }
  const directory = values.workspace || process.env.BRODUS_WORKSPACE || process.env.COPPERLAB_WORKSPACE;
  if (!directory) throw new Error('Set --workspace or COPPERLAB_WORKSPACE to a dedicated local directory.');
  const workspace = resolve(directory);
  await mkdir(workspace, { recursive: true, mode: 0o700 });
  const tools = toolRegistry(new ProjectStore(workspace));
  if (values['http-port'] === undefined) return stdio(tools);
  const port = Number(values['http-port']);
  const token = process.env.BRODUS_MCP_TOKEN || process.env.COPPERLAB_MCP_TOKEN;
  if (!Number.isInteger(port) || port < 1 || port > 65535) throw new Error('The HTTP port must be between 1 and 65535.');
  if (!token || !/^[A-Za-z0-9._~+/=-]{32,512}$/.test(token)) throw new Error('Set COPPERLAB_MCP_TOKEN to a random bearer token of at least 32 characters.');
  return http(tools, port, token);
}

function stdio(tools) {
  const dispatch = protocol(tools, { stdio: true });
  const send = response => { if (response) process.stdout.write(JSON.stringify(response) + '\n'); };
  process.stdout.on('error', error => {
    if (error.code === 'EPIPE') process.exit(0);
    process.exitCode = 1;
  });
  let line = '', bytes = 0, overflow = false, active = 0;
  const consume = text => {
    if (!text.trim()) return;
    let request;
    try { request = JSON.parse(text); }
    catch { send(rpcError(null, -32700, 'Parse error')); return; }
    const hasId = request && Object.hasOwn(request, 'id');
    if (hasId && active >= 8) { send(rpcError(request.id, -32000, 'Server is busy. Retry later.')); return; }
    if (hasId) active++;
    dispatch(request).then(send).catch(error => {
      console.error(error.message);
      if (hasId) send(rpcError(request.id, -32603, 'Internal error'));
    }).finally(() => { if (hasId) active--; });
  };
  function append(chunk) {
    if (overflow) return;
    bytes += Buffer.byteLength(chunk);
    if (bytes > maxMessageBytes) { overflow = true; line = ''; return; }
    line += chunk;
  }
  process.stdin.setEncoding('utf8');
  process.stdin.on('data', chunk => {
    const lines = chunk.split('\n');
    for (const segment of lines.slice(0, -1)) {
      append(segment);
      if (overflow) send(rpcError(null, -32600, 'Message too large'));
      else consume(line);
      line = '';
      bytes = 0;
      overflow = false;
    }
    append(lines.at(-1));
  });
  process.stdin.on('end', () => { if (!overflow) consume(line); });
}

function http(tools, port, token) {
  const dispatch = protocol(tools);
  const secret = Buffer.from('Bearer ' + token);
  let active = 0;
  const server = createServer(async (request, response) => {
    const answer = (status, data) => {
      if (response.destroyed) return;
      if (data) response.writeHead(status, { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' }).end(JSON.stringify(data));
      else response.writeHead(status).end();
    };
    if (request.url !== '/mcp') return answer(404);
    if (request.headers.origin) return answer(403);
    const supplied = Buffer.from(request.headers.authorization ?? '');
    if (supplied.length !== secret.length || !timingSafeEqual(supplied, secret)) {
      response.setHeader('WWW-Authenticate', 'Bearer');
      return answer(401);
    }
    if (request.method !== 'POST') {
      response.setHeader('Allow', 'POST');
      return answer(405);
    }
    if (!/^application\/json(?:\s*;|$)/i.test(request.headers['content-type'] ?? '')) return answer(415);
    if (!request.headers.accept?.includes('application/json') || !request.headers.accept.includes('text/event-stream')) return answer(406);
    if (active >= 8) return answer(503);
    active++;
    const controller = new AbortController();
    response.once('close', () => { if (!response.writableEnded) controller.abort(); });
    try {
      const chunks = [];
      let bytes = 0;
      let oversized = false;
      for await (const chunk of request) {
        bytes += chunk.length;
        if (bytes > maxMessageBytes) {
          if (!oversized) answer(413);
          oversized = true;
        }
        if (!oversized) chunks.push(chunk);
      }
      if (oversized) return;
      let message;
      try { message = JSON.parse(Buffer.concat(chunks).toString('utf8')); }
      catch { return answer(400, rpcError(null, -32700, 'Parse error')); }
      const version = requestVersion(message);
      const headerVersion = request.headers['mcp-protocol-version'];
      if (version !== undefined || headerVersion === modernVersion) {
        if (headerVersion !== version || request.headers['mcp-method'] !== message?.method
          || (message?.method === 'tools/call' && request.headers['mcp-name'] !== message?.params?.name)) {
          return answer(400, rpcError(message?.id, -32020, 'MCP headers do not match the request body'));
        }
        if (version !== modernVersion) return answer(400, unsupportedVersion(message?.id));
      } else if (headerVersion && !legacyVersions.includes(headerVersion)) return answer(400, unsupportedVersion(message?.id));
      const result = await dispatch(message, controller.signal);
      if (!result) return answer(202);
      return answer(result.error?.code === -32601 && version === modernVersion ? 404 : 200, result);
    } catch (error) {
      console.error(error.message);
      return answer(500, rpcError(null, -32603, 'Internal error'));
    } finally {
      active--;
    }
  });
  server.on('error', error => { console.error(error.message); process.exitCode = 1; });
  server.listen(port, '127.0.0.1', () => console.error('Brodus MCP listening on http://127.0.0.1:' + port + '/mcp'));
}

start().catch(error => { console.error(error.message); process.exitCode = 1; });
