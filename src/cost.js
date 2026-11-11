import { csvCell, partOf } from './model.js';

const precision = 1000000n;
const currencyPattern = /^[A-Z]{3}$/;
const mpnKey = text => text.trim().toUpperCase();
const amountPattern = /^\d{1,9}(?:\.\d{1,6})?$/;
const numberOf = (value, max = 10000000) => Number.isSafeInteger(value) && value > 0 && value <= max;

function fixed(value) {
  const text = String(value).trim();
  if (!amountPattern.test(text)) throw new Error('Price must be a nonnegative decimal with up to six fractional digits.');
  const [units, fraction = ''] = text.split('.');
  return BigInt(units) * precision + BigInt(fraction.padEnd(6, '0'));
}
function decimal(value) {
  const fraction = String(value % precision).padStart(6, '0').replace(/0+$/, '');
  return String(value / precision) + (fraction ? '.' + fraction : '');
}

export function bomDemand(project, options = {}) {
  const { boards = 1, currency = 'USD', dnp = [] } = options;
  if (!numberOf(boards, 10000) || !currencyPattern.test(currency) || !Array.isArray(dnp)
    || dnp.some(ref => !project.components.some(c => c.id === ref && partOf(c).footprint))) {
    throw new Error('Enter a valid board quantity, ISO currency code, and DNP references.');
  }
  const skipped = new Set(dnp);
  const lines = new Map();
  for (const c of project.components.filter(c => partOf(c).footprint && !skipped.has(c.id))) {
    const fields = c.parameters ?? {};
    const value = fields.MPN || fields['Manufacturer Part Number'] || '';
    const mpn = value.trim();
    const maker = (fields.Manufacturer || '').trim();
    const key = mpn ? mpnKey(mpn) + '\u0000' + maker.toUpperCase() : '#' + c.id;
    if (!lines.has(key)) lines.set(key, { key, mpn, manufacturer: maker, refs: [], value: c.value, required: 0 });
    const line = lines.get(key);
    line.refs.push(c.id);
    line.required += boards;
  }
  return { boards, currency, lines: [...lines.values()] };
}

export function readQuotes(input) {
  if (!Array.isArray(input) || input.length > 600) throw new Error('Provide a quote array of up to 600 entries.');
  return input.map(quote => {
    const { mpn, manufacturer = '', supplier, currency, url, observedAt, minOrder = 1, multiple = 1, available, breaks } = quote ?? {};
    if (typeof mpn !== 'string' || !mpn.trim() || mpn.length > 160 || typeof manufacturer !== 'string' || manufacturer.length > 160
      || typeof supplier !== 'string' || !supplier.trim() || supplier.length > 120 || !currencyPattern.test(currency)
      || !numberOf(minOrder) || !numberOf(multiple) || (available !== undefined && (!Number.isSafeInteger(available) || available < 0))
      || !Array.isArray(breaks) || !breaks.length || breaks.length > 100
      || typeof observedAt !== 'string' || !/^\d{4}-\d\d-\d\dT/.test(observedAt) || !Number.isFinite(Date.parse(observedAt))) {
      throw new Error('Every quote needs an exact MPN, supplier, ISO currency, timestamp, and price breaks.');
    }
    let source;
    try { source = new URL(url); }
    catch { throw new Error('Quotes need a public HTTPS source URL.'); }
    if (source.protocol !== 'https:' || source.username || source.password) throw new Error('Quotes need a public HTTPS source URL.');
    const tiers = breaks.map(tier => {
      if (!numberOf(tier?.quantity)) throw new Error('Price break quantity must be a positive integer.');
      return { quantity: tier.quantity, price: decimal(fixed(tier.price)) };
    }).sort((a, b) => a.quantity - b.quantity);
    if (new Set(tiers.map(tier => tier.quantity)).size !== tiers.length) throw new Error('Duplicate price break quantity.');
    return { mpn: mpn.trim(), manufacturer: manufacturer.trim(), supplier: supplier.trim(), currency, url: source.href, observedAt,
      minOrder, multiple, available, breaks: tiers };
  });
}

function bestOrder(line, quotes, currency) {
  let best;
  for (const quote of quotes) {
    if (quote.currency !== currency || mpnKey(quote.mpn) !== mpnKey(line.mpn)
      || (line.manufacturer && quote.manufacturer.toUpperCase() !== line.manufacturer.toUpperCase())) continue;
    for (const tier of quote.breaks) {
      const qty = Math.ceil(Math.max(line.required, quote.minOrder, tier.quantity) / quote.multiple) * quote.multiple;
      if (quote.available !== undefined && qty > quote.available) continue;
      const applied = quote.breaks.findLast(item => item.quantity <= qty);
      const unit = fixed(applied.price);
      const total = unit * BigInt(qty);
      if (!best || total < best.total || (total === best.total && qty < best.qty)) best = { quote, qty, unit, total };
    }
  }
  return best;
}

export function calculateCost(project, input = [], options = {}) {
  const demand = bomDemand(project, options);
  const quotes = readQuotes(input);
  let subtotal = 0n;
  const lines = demand.lines.map(line => {
    if (!line.mpn) return { ...line, status: 'missing-mpn' };
    const best = bestOrder(line, quotes, demand.currency);
    if (!best) return { ...line, status: 'no-matching-quote' };
    subtotal += best.total;
    return { ...line, status: 'priced', order: best.qty, excess: best.qty - line.required, unit: decimal(best.unit), total: decimal(best.total),
      supplier: best.quote.supplier, url: best.quote.url, observedAt: best.quote.observedAt, availabilityKnown: best.quote.available !== undefined };
  });
  const missing = lines.filter(line => line.status !== 'priced').length;
  return { ...demand, lines, subtotal: decimal(subtotal), missing, complete: lines.length > 0 && missing === 0 };
}

export function costCsv(result) {
  const rows = [['References', 'MPN', 'Manufacturer', 'Required', 'Order', 'Unit', 'Extended', 'Currency', 'Supplier', 'Source', 'Observed at', 'Status']];
  for (const line of result.lines) rows.push([line.refs.join(' '), line.mpn, line.manufacturer, line.required, line.order ?? '',
    line.unit ?? '', line.total ?? '', result.currency, line.supplier ?? '', line.url ?? '', line.observedAt ?? '', line.status]);
  return rows.map(row => row.map(csvCell).join(',')).join('\r\n') + '\r\n';
}
