import { readFile } from 'node:fs/promises';
import { basename, resolve } from 'node:path';
import { fabricateInto, stageDirectory } from '../src/node/output.js';
import { demoProject, readProject } from '../src/model.js';

const [source, destination, ...extra] = process.argv.slice(2);
if (!source || !destination || extra.length) {
  console.error('Usage: npm run fab -- <project.copperlab.json|--demo> <new-output-directory>');
  process.exit(1);
}
try {
  const project = source === '--demo' ? demoProject() : readProject(JSON.parse(await readFile(source, 'utf8')));
  const target = resolve(destination);
  await stageDirectory(target, staging => fabricateInto(project, staging));
  console.log('Generated ' + basename(target) + ' with KiCad PCB, DRC report, Gerbers, Excellon drill, and BOM.');
} catch (error) {
  console.error(error.message);
  process.exitCode = 1;
}
