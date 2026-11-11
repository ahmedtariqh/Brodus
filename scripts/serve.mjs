import { createServer } from 'node:http';
import { randomUUID, timingSafeEqual } from 'node:crypto';
import { createReadStream } from 'node:fs';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { askCowork, llmConfigured } from '../src/node/llm.js';
import { importLimit, integrationFormats, runImport } from '../src/node/integrations.js';
import { priceBom, priceCapabilities } from '../src/node/prices.js';
import { readProject } from '../src/model.js';

const port = Number(process.env.PORT || '4173');
const files = new Map([
  ['/', 'index.html'],
  ['/index.html', 'index.html'],
  ['/dist/Brodus.html', 'dist/Brodus.html'],
  ...['app.js', 'draw.js', 'export.js', 'model.js', 'simulate.js', 'jobs.js', 'edits.js', 'router.js', 'cowork.js', 'import.js', 'reuse.js', 'kicad-library.js', 'cost.js', 'style.css']
    .map(name => ['/src/' + name, 'src/' + name]),
]);
const types = { html: 'text/html', css: 'text/css', js: 'text/javascript', svg: 'image/svg+xml', pdf: 'application/pdf' };
const cache = new Map();
const nativeRoot = await mkdtemp(join(tmpdir(), 'copperlab-native-'));
const active = { llm: 0, native: 0, pricing: 0 };
const webToken = process.env.BRODUS_WEB_TOKEN || process.env.COPPERLAB_WEB_TOKEN;
if (webToken && webToken.length < 32) throw new Error('COPPERLAB_WEB_TOKEN needs at least 32 characters.');
const auth = webToken ? Buffer.from('Basic ' + Buffer.from('brodus:' + webToken).toString('base64')) : null;
const allowedHosts = new Set(['127.0.0.1:' + port, 'localhost:' + port]);
const trustedOrigin = process.env.BRODUS_WEB_ORIGIN || process.env.COPPERLAB_WEB_ORIGIN;
if (trustedOrigin) {
  const origin = new URL(trustedOrigin);
  if (origin.protocol !== 'https:' || !auth || origin.origin !== trustedOrigin) throw new Error('A web origin requires an exact HTTPS origin and a web token.');
  allowedHosts.add(origin.host);
}

async function jsonBody(request, maximum) {
  const chunks = [];
  let bytes = 0;
  if (!/^application\/json(?:\s*;|$)/i.test(request.headers['content-type'] ?? '')) throw new Error('Use an application/json request.');
  for await (const chunk of request) {
    bytes += chunk.length;
    if (bytes > maximum) throw new Error('The request exceeds the upload limit.');
    chunks.push(chunk);
  }
  return JSON.parse(Buffer.concat(chunks).toString('utf8'));
}

const server = createServer(async (request, response) => {
  const json = (code, content) => response.writeHead(code, { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' }).end(JSON.stringify(content));
  const host = request.headers.host;
  const requestOrigin = trustedOrigin && new URL(trustedOrigin).host === host ? trustedOrigin : 'http://' + host;
  if (!allowedHosts.has(host) || request.headers['sec-fetch-site'] === 'cross-site'
    || (request.headers.origin && request.headers.origin !== requestOrigin)) return response.writeHead(403).end('Invalid request origin');
  if (auth) {
    const actual = Buffer.from(request.headers.authorization ?? '');
    if (actual.length !== auth.length || !timingSafeEqual(actual, auth)) {
      return response.writeHead(401, { 'WWW-Authenticate': 'Basic realm="Brodus"' }).end('Authentication required');
    }
  }
  response.setHeader('X-Content-Type-Options', 'nosniff');
  response.setHeader('Referrer-Policy', 'no-referrer');
  const path = new URL(request.url, 'http://localhost').pathname;
  const controller = new AbortController();
  response.once('close', () => { if (!response.writableEnded) controller.abort(); });
  if (request.method === 'GET' && path === '/api/status') return json(200, { llm: llmConfigured(), integrations: integrationFormats, pricing: priceCapabilities() });
  if (request.method === 'POST' && path === '/api/cowork') {
    if (active.llm >= 2) return json(503, { error: 'Two requests are already running. Try again shortly.' });
    active.llm++;
    try {
      const args = await jsonBody(request, 2 * 1024 * 1024);
      response.writeHead(200, { 'Content-Type': 'application/x-ndjson', 'Cache-Control': 'no-store', 'X-Accel-Buffering': 'no' });
      response.flushHeaders();
      const emit = data => { if (!response.destroyed) response.write(JSON.stringify(data) + '\n'); };
      try {
        const result = await askCowork(args.project, args.prompt, args.share, controller.signal, status => emit({ status }));
        emit({ result });
      } catch (error) { emit({ error: error.message }); }
      if (!response.destroyed) response.end();
    } catch (error) { if (!response.destroyed) json(400, { error: error.message }); }
    finally { active.llm--; }
    return;
  }
  if (request.method === 'POST' && path === '/api/prices') {
    if (active.pricing >= 2) return json(503, { error: 'Two pricing requests are already running.' });
    active.pricing++;
    try {
      const args = await jsonBody(request, 2 * 1024 * 1024);
      const result = await priceBom(readProject(args.project), args.options, args.quotes, controller.signal);
      if (!response.destroyed) return json(200, result);
    } catch (error) { if (!response.destroyed) return json(400, { error: error.message }); }
    finally { active.pricing--; }
    return;
  }
  if (request.method === 'POST' && path === '/api/import') {
    if (active.native >= 2) return json(503, { error: 'Two imports are already running. Try again shortly.' });
    active.native++;
    try {
      const args = await jsonBody(request, Math.ceil(importLimit * 4 / 3) + 2048);
      if (typeof args.data !== 'string' || !/^[A-Za-z0-9+/]*={0,2}$/.test(args.data)) throw new Error('Invalid file encoding.');
      const id = randomUUID();
      const manifest = await runImport(args.filename, Buffer.from(args.data, 'base64'), join(nativeRoot, id), controller.signal);
      if (manifest.project) return json(200, manifest);
      const artifacts = [...manifest.artifacts, { name: 'manifest.json' }];
      cache.set(id, new Set(artifacts.map(file => file.name)));
      if (cache.size > 8) {
        const oldest = cache.keys().next().value;
        cache.delete(oldest);
        await rm(join(nativeRoot, oldest), { recursive: true, force: true });
      }
      return json(200, { ...manifest, artifacts: artifacts.map(file => ({ ...file, url: '/api/artifacts/' + id + '/' + file.name })) });
    } catch (error) { if (!response.destroyed) return json(400, { error: error.message }); }
    finally { active.native--; }
    return;
  }
  const artifact = path.match(/^\/api\/artifacts\/([a-f0-9-]+)\/([a-z0-9_.-]+)$/);
  if (request.method === 'GET' && artifact && cache.get(artifact[1])?.has(artifact[2])) {
    const stream = createReadStream(join(nativeRoot, artifact[1], artifact[2]));
    stream.once('error', () => {
      if (!response.headersSent) response.writeHead(404).end('Artifact not found');
      else response.destroy();
    });
    stream.once('open', () => {
      response.writeHead(200, { 'Content-Type': types[artifact[2].split('.').at(-1)] ?? 'application/octet-stream',
        'Content-Disposition': (artifact[2] === 'preview.svg' ? 'inline' : 'attachment') + '; filename="' + artifact[2] + '"',
        'Content-Security-Policy': "default-src 'none'; style-src 'unsafe-inline'; sandbox", 'Cache-Control': 'no-store' });
      stream.pipe(response);
    });
    return;
  }
  const file = files.get(path);
  if (!file || request.method !== 'GET') return response.writeHead(404).end('Not found');
  try {
    const bytes = await readFile(new URL('../' + file, import.meta.url));
    response.writeHead(200, { 'Content-Type': types[file.split('.').at(-1)] + '; charset=utf-8' }).end(bytes);
  } catch { response.writeHead(404).end('Not found'); }
});
server.listen(port, '127.0.0.1', () => console.log('Brodus is running at http://127.0.0.1:' + port));
for (const name of ['SIGINT', 'SIGTERM']) process.once(name, () => {
  server.close();
  rm(nativeRoot, { recursive: true, force: true }).finally(() => process.exit(0));
});
