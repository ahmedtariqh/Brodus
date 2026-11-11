import { readFile, stat, writeFile } from 'node:fs/promises';
import { basename, resolve } from 'node:path';
import { runImport, importLimit } from '../src/node/integrations.js';
import { stageDirectory } from '../src/node/output.js';

const [file, directory, ...extra] = process.argv.slice(2);
if (!file || !directory || extra.length) {
  console.error('Usage: npm run import -- <design-file> <new-output-directory>');
  process.exit(1);
}
try {
  if ((await stat(file)).size > importLimit) throw new Error('Choose a design file up to 8 MiB.');
  const destination = resolve(directory);
  const imported = await runImport(basename(file), await readFile(file), destination);
  if (imported.project) {
    await stageDirectory(destination, folder => writeFile(resolve(folder, 'design.copperlab.json'), JSON.stringify(imported.project, null, 2) + '\n'));
    delete imported.project;
  }
  console.log(JSON.stringify(imported, null, 2));
} catch (error) {
  console.error(error.message);
  process.exitCode = 1;
}
