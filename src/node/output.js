import { execFile } from 'node:child_process';
import { createHash } from 'node:crypto';
import { lstat, mkdir, mkdtemp, readFile, readdir, rename, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { promisify } from 'node:util';
import { bom, checkForFabrication, kicadBoard } from '../export.js';
import { makeJobFiles } from '../jobs.js';

const exec = promisify(execFile);
const kib = 1024;
const json = data => JSON.stringify(data, null, 2) + '\n';
export const sha256 = bytes => createHash('sha256').update(bytes).digest('hex');

export async function stageDirectory(target, build, signal) {
  signal?.throwIfAborted();
  await mkdir(dirname(target), { recursive: true });
  try {
    await lstat(target);
    throw new Error('Output already exists. Choose a new destination.');
  } catch (error) {
    if (error.code !== 'ENOENT') throw error;
  }
  const temporary = await mkdtemp(join(dirname(target), '.copperlab-'));
  try {
    const result = await build(temporary);
    signal?.throwIfAborted();
    await rename(temporary, target);
    return result;
  } finally {
    await rm(temporary, { recursive: true, force: true });
  }
}

async function runKiCad(args, signal) {
  try {
    return await exec(process.env.KICAD_CLI || 'kicad-cli', ['pcb', ...args],
      { timeout: 120000, maxBuffer: 512 * kib, windowsHide: true, signal });
  } catch (error) {
    if (error.code === 'ENOENT') throw new Error('KiCad CLI is required. Install KiCad 9 or set KICAD_CLI.');
    throw error;
  }
}

async function drcFiles(project, directory, signal) {
  const board = join(directory, 'board.kicad_pcb');
  const report = join(directory, 'drc.json');
  await writeFile(board, kicadBoard(project));
  await runKiCad(['drc', '--format', 'json', '--output', report, board], signal);
  return { board, drc: JSON.parse(await readFile(report, 'utf8')) };
}

export async function checkWithKiCad(project, signal) {
  const temporary = await mkdtemp(join(tmpdir(), 'copperlab-drc-'));
  try { return (await drcFiles(project, temporary, signal)).drc; }
  finally { await rm(temporary, { recursive: true, force: true }); }
}

export async function fabricateInto(project, output, signal, dnp = new Set()) {
  checkForFabrication(project);
  await mkdir(output, { recursive: true });
  const { board, drc } = await drcFiles(project, output, signal);
  const findings = [...drc.violations, ...drc.unconnected_items].map(item => item.description);
  if (findings.length) throw new Error('KiCad DRC blocked fabrication.\n' + findings.join('\n'));
  const gerbers = join(output, 'gerbers');
  const drill = join(output, 'drill');
  await mkdir(gerbers);
  await mkdir(drill);
  await runKiCad(['export', 'gerbers', '--layers', 'F.Cu,B.Cu,F.Mask,B.Mask,F.SilkS,B.SilkS,Edge.Cuts', '--output', gerbers + '/', board], signal);
  await runKiCad(['export', 'drill', '--format', 'excellon', '--excellon-separate-th', '--output', drill + '/', board], signal);
  await writeFile(join(output, 'bom.csv'), bom({ ...project, components: project.components.filter(c => !dnp.has(c.id)) }));
}

async function outputEntries(directory, prefix = '') {
  const items = await readdir(directory, { withFileTypes: true });
  const entries = [];
  for (const item of items.sort((a, b) => a.name.localeCompare(b.name, 'en'))) {
    const path = prefix + item.name;
    const actual = join(directory, item.name);
    if (item.isDirectory()) entries.push(...await outputEntries(actual, path + '/'));
    else if (item.isFile()) {
      const bytes = await readFile(actual);
      entries.push({ path, bytes: bytes.length, sha256: sha256(bytes) });
    }
  }
  return entries;
}

export async function runOutputJob(project, job, destination, source = {}, signal) {
  signal?.throwIfAborted();
  const output = makeJobFiles(project, job);
  return stageDirectory(destination, async staging => {
    for (const [path, contents] of Object.entries(output.files)) {
      signal?.throwIfAborted();
      const target = join(staging, path);
      await mkdir(dirname(target), { recursive: true });
      await writeFile(target, contents);
    }
    for (const entry of output.fabrication) await fabricateInto(entry.project, join(staging, entry.path), signal, entry.dnp);
    const manifest = {
      version: 1, generatedAt: new Date().toISOString(), project: project.title, source,
      sourceSha256: sha256(JSON.stringify(project)), job: output.plan.job, checks: output.plan.checks,
      variants: output.plan.variants, artifacts: await outputEntries(staging),
    };
    await writeFile(join(staging, 'manifest.json'), json(manifest));
    return manifest;
  }, signal);
}
