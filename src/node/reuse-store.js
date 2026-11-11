import { randomUUID } from 'node:crypto';
import { link, mkdir, readdir, readFile, rm, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { readReuseEntry } from '../reuse.js';

export class ReuseStore {
  constructor(root) { this.directory = join(root, 'reuse-library'); }

  async list() {
    let files;
    try { files = await readdir(this.directory); }
    catch (error) { if (error.code === 'ENOENT') return []; throw error; }
    return Promise.all(files.filter(name => /^[a-z0-9-]{1,64}\.json$/.test(name)).sort().map(name => this.get(name.slice(0, -5))));
  }

  async get(id) {
    if (!/^[a-z0-9-]{1,64}$/.test(id)) throw new Error('Invalid reusable entry ID.');
    try { return readReuseEntry(JSON.parse(await readFile(join(this.directory, id + '.json'), 'utf8'))); }
    catch (error) { if (error.code === 'ENOENT') throw new Error('Reusable entry not found.'); throw error; }
  }

  async add(entry) {
    const value = readReuseEntry(entry);
    await mkdir(this.directory, { recursive: true, mode: 0o700 });
    const temp = join(this.directory, '.pending-' + randomUUID());
    try {
      await writeFile(temp, JSON.stringify(value, null, 2), { flag: 'wx', mode: 0o600 });
      await link(temp, join(this.directory, value.id + '.json'));
    } catch (error) {
      if (error.code !== 'EEXIST') throw error;
      if (JSON.stringify(await this.get(value.id)) !== JSON.stringify(value)) throw new Error('A different library entry already uses this ID.');
    } finally { await rm(temp, { force: true }); }
    return value;
  }
}
