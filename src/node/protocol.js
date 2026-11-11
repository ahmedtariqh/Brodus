import { validate } from './tools.js';

export const modernVersion = '2026-07-28';
export const legacyVersions = ['2025-11-25', '2025-06-18', '2025-03-26', '2024-11-05'];
export const supportedVersions = [modernVersion, ...legacyVersions];
const versionKey = 'io.modelcontextprotocol/protocolVersion';
const infoKey = 'io.modelcontextprotocol/serverInfo';
const info = { name: 'brodus', version: '0.4.0' };
const capabilities = { tools: {} };
const instructions = 'Inspect projects before editing. Preview changes against the same base revision. Cowork drafts require human review and model requests require approval to share design context. Run jobs against explicit revisions and use their manifests to retrieve artifacts.';
export const maxMessageBytes = 4 * 1024 * 1024;
export const requestVersion = request => request?.params?._meta?.[versionKey];
export const rpcError = (id, code, message, data) => ({ jsonrpc: '2.0', id: id ?? null, error: { code, message, data } });
export const unsupportedVersion = id => rpcError(id, -32022, 'Unsupported protocol version', { supported: supportedVersions });
const validId = id => typeof id === 'string' || Number.isSafeInteger(id);

export function protocol(tools, { stdio = false } = {}) {
  let legacy = null;
  let modernSelected = false;
  const pending = new Map();

  return async function dispatch(request, externalSignal) {
    if (!request || request.jsonrpc !== '2.0' || typeof request.method !== 'string'
      || (Object.hasOwn(request, 'id') && !validId(request.id))) return rpcError(null, -32600, 'Invalid request');
    const { id, method, params = {} } = request;
    if (!params || typeof params !== 'object' || Array.isArray(params)) {
      return id === undefined ? undefined : rpcError(id, -32602, 'Invalid params');
    }
    const version = requestVersion(request);
    const modern = version === modernVersion;
    if (id === undefined) {
      if (method === 'notifications/cancelled' && stdio) pending.get(params.requestId)?.abort();
      return;
    }
    if (version !== undefined && !modern) return unsupportedVersion(id);
    const result = payload => ({ jsonrpc: '2.0', id, result: modern
      ? { resultType: 'complete', ...payload, _meta: { [infoKey]: info } } : payload });
    if (method === 'server/discover') {
      if (!modern) return unsupportedVersion(id);
      return result({ supportedVersions, capabilities, instructions });
    }
    if (method === 'initialize') {
      if (modern || (stdio && modernSelected)) return rpcError(id, -32601, 'Use server/discover for modern MCP');
      if (typeof params.protocolVersion !== 'string') return rpcError(id, -32602, 'protocolVersion is required');
      const selected = legacyVersions.includes(params.protocolVersion) ? params.protocolVersion : legacyVersions[0];
      if (stdio) legacy = selected;
      return result({ protocolVersion: selected, capabilities, serverInfo: info, instructions });
    }
    if (stdio && modern) modernSelected = true;
    if (stdio && !legacy && !modern && method !== 'ping') return rpcError(id, -32000, 'Initialize or send modern MCP metadata');
    if (stdio && modernSelected && !modern) return rpcError(id, -32000, 'Send modern MCP metadata');
    if (method === 'ping') return result({});
    if (method === 'tools/list') return result({ tools: [...tools.values()].map(tool => tool.definition) });
    if (method !== 'tools/call') return rpcError(id, -32601, 'Method not found');
    const tool = tools.get(params.name);
    if (!tool) return rpcError(id, -32602, 'Unknown tool');
    const args = params.arguments === undefined ? {} : params.arguments;
    try { validate(tool.definition.inputSchema, args); }
    catch (error) { return rpcError(id, -32602, error.message); }
    if (stdio && pending.has(id)) return rpcError(id, -32600, 'Request ID is already in flight');
    const controller = new AbortController();
    if (stdio) pending.set(id, controller);
    const signal = externalSignal ? AbortSignal.any([controller.signal, externalSignal]) : controller.signal;
    try {
      const data = await tool.handler(args, signal);
      if (signal.aborted) return;
      const content = [{ type: 'text', text: JSON.stringify(data) }];
      return result(legacy === '2024-11-05' || legacy === '2025-03-26' ? { content } : { content, structuredContent: data });
    } catch (error) {
      if (signal.aborted) return;
      return result({ content: [{ type: 'text', text: error.message }], isError: true });
    } finally {
      if (stdio) pending.delete(id);
    }
  };
}
