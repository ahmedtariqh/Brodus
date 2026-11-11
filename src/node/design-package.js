import { execFile } from 'node:child_process';
import { mkdir, readdir, readFile, stat, writeFile } from 'node:fs/promises';
import { basename, dirname, extname, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';
import { inspectKiCadLibrary } from '../kicad-library.js';
import { readReusePack } from '../reuse.js';
import { readProject } from '../model.js';
import { sha256, stageDirectory } from './output.js';

const command = promisify(execFile);
const unpacker = fileURLToPath(new URL('../../scripts/unpack-design.py', import.meta.url));
const kicadFiles = new Set(['.kicad_pro', '.kicad_sch', '.kicad_pcb', '.kicad_sym', '.kicad_mod', '.kicad_dru', '.kicad_wks']);
const altiumFiles = new Set(['.prjpcb', '.schdoc', '.pcbdoc', '.schlib', '.pcblib', '.intlib']);
const run = (file, args, cwd, signal) => command(file, args, { cwd, signal, timeout: 45000, maxBuffer: 256 * 1024, windowsHide: true });

export function detectPackage(filename, bytes) {
  const ext = extname(filename).toLowerCase();
  if (ext === '.zip' || bytes.subarray(0, 4).equals(Buffer.from([80, 75, 3, 4]))) return 'design-package';
  if (['.kicad_sym', '.kicad_mod'].includes(ext)) return 'kicad-library';
  if (['.schlib', '.pcblib', '.intlib'].includes(ext)) return 'altium-library';
  if (['.kicad_pro', '.prjpcb'].includes(ext)) return 'project-descriptor';
  return null;
}

async function filesBelow(root, path = root) {
  const output = [];
  for (const item of (await readdir(path, { withFileTypes: true })).sort((a, b) => a.name.localeCompare(b.name))) {
    if (item.name.startsWith('.') || item.name === '__MACOSX') continue;
    const current = join(path, item.name);
    if (item.isDirectory()) output.push(...await filesBelow(root, current));
    else if (item.isFile()) output.push({ path: current, name: relative(root, current), ext: extname(item.name).toLowerCase() });
  }
  return output;
}

function nestedSheetPaths(text) {
  const pattern = /\(\s*property\s+"(?:Sheetfile|Sheet File)"\s+"((?:[^"\\]|\\.)*)"/gi;
  return [...text.matchAll(pattern)].map(match => match[1]);
}
const relativeOnly = path => path && !/[\\:\x00$]/.test(path) && !path.startsWith('/') && !path.split('/').includes('..');
const errorText = error => String(error.stderr || error.message).replace(/[\r\n]+/g, ' ').slice(0, 300);

export async function runDesignPackage(format, filename, bytes, destination, convertBoard, signal) {
  if (format === 'project-descriptor') throw new Error('Zip the project descriptor with its schematics, PCB, local libraries, and other project files, then import the ZIP.');
  return stageDirectory(destination, async folder => {
    const notes = [], artifacts = [], index = [], entries = [];
    const nativeFootprints = [], symbolBindings = [];
    const editable = [];
    const append = async name => artifacts.push({ name, bytes: (await stat(join(folder, name))).size });
    const original = format === 'design-package' ? 'original.zip' : 'original' + extname(filename).toLowerCase();
    const local = join(folder, original);
    await writeFile(local, bytes);
    await append(original);
    let items = [{ path: local, name: filename, ext: extname(filename).toLowerCase() }];
    let root = folder;
    if (format === 'design-package') {
      root = join(folder, 'native');
      await mkdir(root);
      try { await run(process.env.BRODUS_PYTHON || 'python3', [unpacker, local, root], folder, signal); }
      catch (error) { throw new Error('Could not extract the design package. ' + errorText(error)); }
      items = await filesBelow(root);
      if (!items.some(item => kicadFiles.has(item.ext) || altiumFiles.has(item.ext) || item.ext === '.json' || item.ext === '.copperlab')) {
        throw new Error('No supported project or library files were found in the package.');
      }
    }
    const boards = items.filter(item => item.ext === '.kicad_pcb');
    const schematic = items.filter(item => item.ext === '.kicad_sch');
    const altium = items.filter(item => item.ext === '.pcbdoc');
    const sheetChildren = new Set();
    const unsafeSheets = new Set();
    for (const item of schematic) {
      for (const child of nestedSheetPaths(await readFile(item.path, 'utf8'))) {
        if (!relativeOnly(child)) { unsafeSheets.add(item.path); continue; }
        const target = resolve(dirname(item.path), child);
        sheetChildren.add(target);
        if (!schematic.some(other => other.path === target)) notes.push(item.name + ' refers to a sheet absent from the archive: ' + child);
      }
    }
    for (const item of items) {
      if (['.kicad_sym', '.kicad_mod'].includes(item.ext)) {
        try {
          const library = inspectKiCadLibrary(item.name, await readFile(item.path, 'utf8'));
          index.push(...library.index.slice(0, 500).map(entry => ({ ...entry, file: item.name })));
          const accepted = library.entries.slice(0, Math.max(0, 150 - entries.length));
          entries.push(...accepted);
          for (const entry of accepted) {
            const record = library.index.find(row => row.name === entry.name);
            if (item.ext === '.kicad_mod') nativeFootprints.push({ entry, library: basename(dirname(item.path), '.pretty') });
            else if (record?.footprint) symbolBindings.push({ entry, reference: record.footprint });
          }
        } catch (error) { notes.push(item.name + '. ' + error.message); }
      }
      if (['.json', '.copperlab'].includes(item.ext)) {
        try {
          const data = JSON.parse(await readFile(item.path, 'utf8'));
          if (data.format === 'brodus-library') entries.push(...readReusePack(data).slice(0, Math.max(0, 150 - entries.length)));
          else if (data.version === 1 && Array.isArray(data.components)) editable.push({ name: item.name, project: readProject(data) });
        } catch (error) { notes.push(item.name + '. ' + error.message); }
      }
    }
    if (index.length) {
      await writeFile(join(folder, 'library-index.json'), JSON.stringify(index, null, 2) + '\n');
      await append('library-index.json');
    }
    if (entries.length) {
      for (const { entry, reference } of symbolBindings) {
        const [nickname, name] = reference.includes(':') ? reference.split(':') : [null, reference];
        const candidates = nativeFootprints.filter(item => item.entry.name === name);
        const exact = candidates.filter(item => item.library === nickname);
        const selected = (exact.length === 1 ? exact : candidates.length === 1 ? candidates : [])[0]?.entry;
        if (selected?.device.pins.length === entry.device.pins.length) {
          entry.device.pins.forEach((pin, i) => { pin.pad = { ...selected.device.pins[i].pad }; });
        }
      }
      const unique = [...new Map(entries.map(entry => [entry.id, entry])).values()];
      await writeFile(join(folder, 'editable-library.json'), JSON.stringify({ format: 'brodus-library', version: 1, entries: unique }, null, 2) + '\n');
      await append('editable-library.json');
    }
    if (editable.length === 1) {
      await writeFile(join(folder, 'editable-project.json'), JSON.stringify(editable[0].project, null, 2) + '\n');
      await append('editable-project.json');
    } else if (editable.length > 1) notes.push('The archive contains several editable Brodus projects. Open the desired source from the preserved archive.');
    const cli = process.env.KICAD_CLI || 'kicad-cli';
    let findings = 0;
    async function output(file, args) {
      try {
        await run(cli, args, folder, signal);
        await append(file);
        if (file.endsWith('-drc.json') || file.endsWith('-erc.json')) {
          const report = JSON.parse(await readFile(join(folder, file), 'utf8'));
          findings += (report.violations ?? []).length + (report.unconnected_items ?? []).length
            + (report.sheets ?? []).reduce((sum, sheet) => sum + (sheet.violations ?? []).length, 0);
        }
      } catch (error) {
        if (signal?.aborted) throw error;
        notes.push(file + '. ' + errorText(error));
      }
    }
    for (const [i, item] of boards.slice(0, 8).entries()) {
      const file = 'board-' + (i + 1) + '-drc.json';
      await output(file, ['pcb', 'drc', '--format', 'json', '-o', join(folder, file), item.path]);
    }
    const mainSheets = schematic.filter(item => !sheetChildren.has(item.path));
    if (unsafeSheets.size) notes.push('Schematic checks were skipped because the package contains an unsafe sheet path.');
    else for (const [i, item] of mainSheets.slice(0, 8).entries()) {
      const prefix = 'sheet-' + (i + 1);
      await output(prefix + '-erc.json', ['sch', 'erc', '--format', 'json', '-o', join(folder, prefix + '-erc.json'), item.path]);
      await output(prefix + '-netlist.xml', ['sch', 'export', 'netlist', '--format', 'kicadxml', '-o', join(folder, prefix + '-netlist.xml'), item.path]);
    }
    for (const [i, item] of altium.slice(0, 4).entries()) {
      try {
        const target = join(folder, 'altium-' + (i + 1));
        await convertBoard(item.name, await readFile(item.path), target, signal);
        const source = join(target, 'design.kicad_pcb'), file = 'altium-' + (i + 1) + '.kicad_pcb';
        await writeFile(join(folder, file), await readFile(source));
        await append(file);
        const report = 'altium-' + (i + 1) + '-drc.json';
        await writeFile(join(folder, report), await readFile(join(target, 'drc.json')));
        await append(report);
        const findingsReport = JSON.parse(await readFile(join(folder, report), 'utf8'));
        findings += (findingsReport.violations ?? []).length + (findingsReport.unconnected_items ?? []).length;
      } catch (error) {
        if (signal?.aborted) throw error;
        notes.push(item.name + '. ' + errorText(error));
      }
    }
    if (items.some(item => ['.prjpcb', '.schdoc', '.schlib', '.pcblib', '.intlib'].includes(item.ext))) {
      notes.push('Altium project, schematic and library documents are preserved in the native intake. Automatic editable conversion is available for supported PCB documents only.');
    }
    if (boards.length > 8 || mainSheets.length > 8 || altium.length > 4) notes.push('All files were preserved. Automatic analysis was capped at 8 KiCad boards, 8 schematic roots, and 4 Altium boards.');
    if (format === 'design-package') notes.push('The original package retains all file bytes and paths. Open the preserved native project in its editor for full design fidelity.');
    const manifest = { format, source: basename(filename), sha256: sha256(bytes), artifacts, findings, notes,
      members: items.map(({ name, ext }) => ({ name, type: ext })), libraryEntries: [...new Map(entries.map(entry => [entry.id, entry])).values()] };
    await writeFile(join(folder, 'manifest.json'), JSON.stringify(manifest, null, 2) + '\n');
    return manifest;
  }, signal);
}
