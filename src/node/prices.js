import { bomDemand, calculateCost, readQuotes } from '../cost.js';

const cache = new Map();
const ttl = 15 * 60 * 1000;
const parseQuantity = value => /^\d[\d,]*$/.test(String(value)) ? Number(String(value).replaceAll(',', '')) : undefined;
const currencyOf = tier => String(tier.Currency ?? '').toUpperCase();
const normalizePart = part => String(part ?? '').trim().toUpperCase();
export const priceCapabilities = () => ({ mouser: Boolean(process.env.BRODUS_MOUSER_KEY), agent: Boolean(process.env.BRODUS_AGENT_QUOTES_URL) });

function supplierDecimal(value) {
  const text = String(value).trim().replace(/^[^\d-]+|[^\d]+$/g, '');
  if (/^\d+(?:\.\d{1,6})?$/.test(text)) return text;
  if (/^\d{1,3}(?:,\d{3})+\.\d{1,6}$/.test(text)) return text.replaceAll(',', '');
  if (/^\d{1,3}(?:\.\d{3})+,\d{1,6}$/.test(text)) return text.replaceAll('.', '').replace(',', '.');
  if (/^\d+,\d{1,2}$/.test(text)) return text.replace(',', '.');
  return '';
}

async function jsonLimit(response) {
  if (!response.ok) throw new Error('Pricing service HTTP ' + response.status + '.');
  let size = 0;
  const chunks = [];
  for await (const chunk of response.body) {
    size += chunk.length;
    if (size > 1024 * 1024) throw new Error('Pricing response exceeded 1 MiB.');
    chunks.push(chunk);
  }
  return JSON.parse(Buffer.concat(chunks).toString('utf8'));
}

export function mouserQuotes(body, line, currency, observedAt) {
  const output = [];
  for (const part of body?.SearchResults?.Parts ?? []) {
    if (normalizePart(part.ManufacturerPartNumber) !== normalizePart(line.mpn)
      || (line.manufacturer && normalizePart(part.Manufacturer) !== normalizePart(line.manufacturer))) continue;
    const tiers = (part.PriceBreaks ?? []).filter(tier => currencyOf(tier) === currency)
      .map(tier => ({ quantity: parseQuantity(tier.Quantity), price: supplierDecimal(tier.Price) }))
      .filter(tier => tier.quantity && /^\d+(?:\.\d{1,6})?$/.test(tier.price));
    if (!tiers.length || !part.ProductDetailUrl) continue;
    const availability = part.AvailabilityInStock ?? part.Availability;
    const available = parseQuantity(availability) ?? parseQuantity(String(availability ?? '').match(/^([\d,]+)\s+(?:in stock|available)/i)?.[1]);
    try {
      output.push(...readQuotes([{ mpn: line.mpn, manufacturer: part.Manufacturer ?? '', supplier: 'Mouser', currency,
        url: part.ProductDetailUrl, observedAt, minOrder: parseQuantity(part.Min ?? part.MinimumOrderQuantity) || 1,
        multiple: parseQuantity(part.Mult ?? part.OrderMultiples) || 1, available, breaks: tiers }]));
    } catch { /* An ambiguous supplier row is not a usable quote. */ }
  }
  return output;
}

async function fromMouser(line, currency, signal) {
  const key = 'mouser:' + currency + ':' + line.key;
  const hit = cache.get(key);
  if (hit && Date.now() - hit.time < ttl) return hit.quotes;
  const url = new URL('https://api.mouser.com/api/v1/search/partnumber');
  url.searchParams.set('apiKey', process.env.BRODUS_MOUSER_KEY);
  const response = await fetch(url, { method: 'POST', redirect: 'error', signal, headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ SearchByPartRequest: { mouserPartNumber: line.mpn, partSearchOptions: '1' } }) });
  const body = await jsonLimit(response);
  if (Array.isArray(body.Errors) && body.Errors.length) throw new Error('Mouser rejected the pricing request.');
  const quotes = mouserQuotes(body, line, currency, new Date().toISOString());
  if (cache.size >= 300) cache.delete(cache.keys().next().value);
  cache.set(key, { time: Date.now(), quotes });
  return quotes;
}

function agentEndpoint() {
  const url = new URL(process.env.BRODUS_AGENT_QUOTES_URL);
  const local = url.protocol === 'http:' && ['127.0.0.1', 'localhost', '[::1]'].includes(url.hostname);
  if ((!local && url.protocol !== 'https:') || url.username || url.password || url.hash) throw new Error('Configure an HTTPS agent bridge or an HTTP loopback bridge.');
  return url;
}

export async function priceBom(project, options = {}, imported = [], outerSignal) {
  const demand = bomDemand(project, options);
  const quotes = readQuotes(imported);
  const { mouser, agent } = priceCapabilities();
  const missing = () => calculateCost(project, quotes, options).lines.filter(line => line.status === 'no-matching-quote');
  const signal = outerSignal ? AbortSignal.any([outerSignal, AbortSignal.timeout(45000)]) : AbortSignal.timeout(45000);
  const notices = [];
  if (mouser) {
    const pending = missing().slice(0, 35);
    for (let i = 0; i < pending.length; i += 3) {
      const results = await Promise.allSettled(pending.slice(i, i + 3).map(line => fromMouser(line, demand.currency, signal)));
      for (const result of results) {
        if (result.status === 'fulfilled') quotes.push(...result.value);
        else notices.push('A Mouser lookup was unavailable.');
      }
      signal.throwIfAborted();
    }
  }
  const needs = missing();
  if (agent && needs.length && options.allowAgent === true) {
    const parts = needs.slice(0, 60).map(({ mpn, manufacturer, required }) => ({ mpn, manufacturer, required }));
    try {
      const headers = { 'Content-Type': 'application/json' };
      if (process.env.BRODUS_AGENT_QUOTES_TOKEN) headers.Authorization = 'Bearer ' + process.env.BRODUS_AGENT_QUOTES_TOKEN;
      const response = await fetch(agentEndpoint(), { method: 'POST', redirect: 'error', headers, signal,
        body: JSON.stringify({ currency: demand.currency, parts }) });
      const answer = await jsonLimit(response);
      quotes.push(...readQuotes(answer.quotes));
    } catch (error) { signal.throwIfAborted(); notices.push('The agent quote bridge returned no usable quotes. ' + error.message); }
  }
  return { ...calculateCost(project, quotes.slice(0, 600), options), notices: [...new Set(notices)], providers: { mouser, agent } };
}
