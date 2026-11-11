import { access, readdir, readFile, stat, writeFile } from 'node:fs/promises';
import { extname, join, resolve } from 'node:path';
import { setTimeout } from 'node:timers/promises';
import { importLimit, runImport } from '../src/node/integrations.js';
import { sha256, stageDirectory } from '../src/node/output.js';

const [inbox, output, ...extra] = process.argv.slice(2);
if (!inbox || !output || extra.length || resolve(inbox) === resolve(output)) {
  console.error('Usage: npm run import:watch -- <input-directory> <different-output-directory>');
  process.exit(1);
}
const source = resolve(inbox), target = resolve(output);
const controller = new AbortController();
for (const signal of ['SIGINT', 'SIGTERM']) process.once(signal, () => controller.abort());
const allowed = new Set(['.json', '.copperlab', '.cir', '.sp', '.spice', '.net', '.kicad_pcb', '.kicad_sch', '.pcbdoc', '.brd', '.zip', '.kicad_sym', '.kicad_mod', '.schlib', '.pcblib', '.intlib']);
const seen = new Map();
console.log('Watching ' + source + ' for stable design files.');
try {
  while (!controller.signal.aborted) {
    const items = await readdir(source, { withFileTypes: true });
    const current = new Set();
    for (const entry of items) {
      if (controller.signal.aborted) break;
      if (!entry.isFile() || !allowed.has(extname(entry.name).toLowerCase())) continue;
      current.add(entry.name);
      const path = join(source, entry.name);
      try {
        const { size, mtimeMs } = await stat(path);
        const key = size + ':' + mtimeMs;
        const prior = seen.get(entry.name);
        if (prior?.key !== key) { seen.set(entry.name, { key, processed: false }); continue; }
        if (prior.processed) continue;
        prior.processed = true;
        if (!size || size > importLimit) throw new Error('Choose a nonempty design file up to 8 MiB.');
        const bytes = await readFile(path);
        if (bytes.length > importLimit) throw new Error("Design file grew beyond the upload limit.");
        const after = await stat(path);
        if (after.mtimeMs !== mtimeMs || after.size !== size) continue;
        const stem = entry.name.toLowerCase().replace(/[^a-z0-9]+/g, '-').slice(0, 50).replace(/^-|-$/g, '') || 'design';
        const destination = join(target, stem + '-' + sha256(bytes).slice(0, 16));
        const exists = await access(destination).then(() => true, error => {
          if (error.code !== 'ENOENT') throw error;
          return false;
        });
        if (exists) continue;
        const imported = await runImport(entry.name, bytes, destination, controller.signal);
        if (imported.project) await stageDirectory(destination, folder => writeFile(join(folder, 'design.copperlab.json'),
          JSON.stringify(imported.project, null, 2) + '\n'), controller.signal);
        console.log('Imported ' + entry.name + ' into ' + destination);
      } catch (error) {
        if (!controller.signal.aborted) console.error(entry.name + '. ' + error.message);
      }
    }
    for (const key of seen.keys()) if (!current.has(key)) seen.delete(key);
    await setTimeout(1250, undefined, { signal: controller.signal });
  }
} catch (error) {
  if (!controller.signal.aborted) { console.error(error.message); process.exitCode = 1; }
}
