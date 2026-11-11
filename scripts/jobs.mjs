import { readFile } from 'node:fs/promises';
import { resolve } from 'node:path';
import { demoProject, readProject } from '../src/model.js';
import { jobProfiles, planJob } from '../src/jobs.js';
import { runOutputJob } from '../src/node/output.js';

const [source, profile, destination, ...extra] = process.argv.slice(2);
if (!source || !profile || !destination || extra.length) {
  console.error('Usage: npm run job -- <project.copperlab.json|--demo> <profile|job.json> <new-directory|--plan>');
  process.exit(1);
}
try {
  const project = source === '--demo' ? demoProject() : readProject(JSON.parse(await readFile(source, 'utf8')));
  const job = Object.hasOwn(jobProfiles, profile) ? profile : JSON.parse(await readFile(profile, 'utf8'));
  const result = destination === '--plan' ? planJob(project, job) : await runOutputJob(project, job, resolve(destination));
  console.log(JSON.stringify(result, null, 2));
} catch (error) {
  console.error(error.message);
  process.exitCode = 1;
}
