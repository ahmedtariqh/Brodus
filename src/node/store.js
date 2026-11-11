import { randomUUID } from 'node:crypto';
import { link, mkdir, open, readFile, readdir, realpath, rm, writeFile } from 'node:fs/promises';
import { isAbsolute, join, relative } from 'node:path';
import { readProject } from '../model.js';
import { runOutputJob, sha256, stageDirectory } from './output.js';

const idPattern = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
const revisionPattern = /^([1-9]\d*)\.json$/;
const encode = value => JSON.stringify(value, null, 2) + '\n';
const row = (revision, project, reason) => ({ revision, date: new Date().toISOString(), reason, project });

export class ProjectStore {
  constructor(root) {
    this.root = root;
  }
  projectDir(id) {
    if (typeof id !== 'string' || !idPattern.test(id)) throw new Error('Invalid project ID.');
    return join(this.root, 'projects', id);
  }
  async create(project, reason) {
    readProject(project);
    const projectId = randomUUID();
    const entry = row(1, project, reason);
    await stageDirectory(this.projectDir(projectId), async directory => {
      await mkdir(join(directory, 'revisions'));
      await writeFile(join(directory, 'revisions', '1.json'), encode(entry), { flag: 'wx', mode: 0o600 });
    });
    return { projectId, ...entry };
  }
  async revisions(id) {
    try {
      const files = await readdir(join(this.projectDir(id), 'revisions'));
      const versions = files.map(file => Number(file.match(revisionPattern)?.[1]))
        .filter(Number.isSafeInteger).sort((a, b) => b - a);
      if (versions.length) return versions;
    } catch (error) {
      if (error.code !== 'ENOENT') throw error;
    }
    throw new Error('Project not found.');
  }
  async get(id, revision) {
    const dir = this.projectDir(id);
    const selected = revision ?? (await this.revisions(id))[0];
    if (!Number.isSafeInteger(selected) || selected < 1) throw new Error('Invalid revision.');
    try {
      const entry = JSON.parse(await readFile(join(dir, 'revisions', selected + '.json'), 'utf8'));
      readProject(entry.project);
      return { projectId: id, ...entry };
    } catch (error) {
      if (error.code === 'ENOENT') throw new Error('Project revision not found.');
      throw error;
    }
  }
  async list() {
    const items = await readdir(join(this.root, 'projects')).catch(error => {
      if (error.code === 'ENOENT') return [];
      throw error;
    });
    const projects = [];
    for (const projectId of items.filter(id => idPattern.test(id)).sort()) {
      const { revision, project, date } = await this.get(projectId);
      projects.push({ projectId, revision, title: project.title, date });
    }
    return projects;
  }
  async history(id, limit = 30) {
    const revisions = (await this.revisions(id)).slice(0, limit);
    return Promise.all(revisions.map(async revision => {
      const { date, reason, project } = await this.get(id, revision);
      return { revision, date, reason, title: project.title };
    }));
  }
  async commit(id, base, project, reason) {
    readProject(project);
    const current = (await this.revisions(id))[0];
    if (current !== base) throw new Error('Revision conflict. Current revision is ' + current + '.');
    const dir = join(this.projectDir(id), 'revisions');
    const entry = row(base + 1, project, reason);
    const temp = join(dir, '.pending-' + randomUUID());
    try {
      await writeFile(temp, encode(entry), { flag: 'wx', mode: 0o600 });
      await link(temp, join(dir, entry.revision + '.json'));
    } catch (error) {
      if (error.code === 'EEXIST') throw new Error('Revision conflict. Reload the current revision.');
      throw error;
    } finally {
      await rm(temp, { force: true });
    }
    return { projectId: id, ...entry };
  }
  releaseDir(projectId, releaseId) {
    if (typeof releaseId !== 'string' || !idPattern.test(releaseId)) throw new Error('Invalid release ID.');
    return join(this.projectDir(projectId), 'releases', releaseId);
  }
  async release(projectId, revision, job, signal) {
    const snapshot = await this.get(projectId, revision);
    const releaseId = randomUUID();
    const manifest = await runOutputJob(snapshot.project, job, this.releaseDir(projectId, releaseId),
      { projectId, revision: snapshot.revision, releaseId }, signal);
    return { releaseId, manifest };
  }
  async getRelease(projectId, releaseId) {
    try {
      return JSON.parse(await readFile(join(this.releaseDir(projectId, releaseId), 'manifest.json'), 'utf8'));
    } catch (error) {
      if (error.code === 'ENOENT') throw new Error('Release not found.');
      throw error;
    }
  }
  async listReleases(projectId) {
    await this.revisions(projectId);
    const dirs = await readdir(join(this.projectDir(projectId), 'releases')).catch(error => {
      if (error.code === 'ENOENT') return [];
      throw error;
    });
    return Promise.all(dirs.filter(id => idPattern.test(id)).sort().map(async releaseId => {
      const m = await this.getRelease(projectId, releaseId);
      return { releaseId, revision: m.source.revision, job: m.job.name, generatedAt: m.generatedAt, artifacts: m.artifacts.length };
    }));
  }
  async artifact(projectId, releaseId, path, offset = 0, length = 32768) {
    const manifest = await this.getRelease(projectId, releaseId);
    const entry = manifest.artifacts.find(item => item.path === path);
    if (!entry && path !== 'manifest.json') throw new Error('Artifact not found in this release.');
    const root = await realpath(this.releaseDir(projectId, releaseId));
    const filename = await realpath(join(root, path));
    const fragment = relative(root, filename);
    if (isAbsolute(fragment) || fragment === '..' || /^\.\.[/\\]/.test(fragment)) throw new Error('Artifact path escapes the release.');
    const file = await open(filename, 'r');
    try {
      const { size } = await file.stat();
      if (offset > size) throw new Error('Offset exceeds the artifact size.');
      const buffer = Buffer.alloc(Math.min(length, size - offset));
      const { bytesRead } = await file.read(buffer, 0, buffer.length, offset);
      const next = offset + bytesRead;
      return { path, offset, totalBytes: size, nextOffset: next < size ? next : null,
        sha256: entry?.sha256 ?? sha256(await readFile(filename)), encoding: 'base64', data: buffer.subarray(0, bytesRead).toString('base64') };
    } finally {
      await file.close();
    }
  }
}
