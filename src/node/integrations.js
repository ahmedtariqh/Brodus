import { execFile } from 'node:child_process';
import { mkdir, open, readFile, readdir, stat, writeFile } from 'node:fs/promises';
import { basename, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';
import { detectImport, importEditable } from '../import.js';
import { sha256, stageDirectory } from './output.js';
import { detectPackage, runDesignPackage } from './design-package.js';

const execute = promisify(execFile);
const converter = fileURLToPath(new URL('../../scripts/kicad-import.py', import.meta.url));
export const importLimit = 8 * 1024 * 1024;
const supported = {
  'kicad-board': '.kicad_pcb', 'kicad-schematic': '.kicad_sch', 'altium-board': '.PcbDoc', 'eagle-board': '.brd',
};
export const integrationFormats = {
  copperlab: 'Editable project JSON', spice: 'Editable linear SPICE schematic',
  'kicad-board': 'Native PCB, DRC, SVG, STEP board envelope and IPC-2581',
  'kicad-schematic': 'Native schematic, ERC, PDF and XML netlist',
  'altium-board': 'PcbDoc via KiCad conversion with PCB outputs',
  'eagle-board': 'EAGLE XML BRD via KiCad conversion with PCB outputs',
  'design-package': 'ZIP project and library intake with native source preservation',
  'kicad-library': 'KiCad symbols and footprints with a native index and editable supported devices',
  'altium-library': 'Native Altium library preservation',
  'brodus-library': 'Portable Brodus snippets, modules, and devices',
};

function runImportCommand(command, args, directory, signal) {
  return execute(command, args, { cwd: directory, signal, timeout: 45000, maxBuffer: 384 * 1024, windowsHide: true });
}

async function convertBoard(format, source, target, run, directory, signal) {
  const importer = format === 'altium-board' ? 'altium' : 'eagle';
  // KiCad 10 exposes this command. KiCad 9 packages the same class of importers in pcbnew.
  const native = await run(['pcb', 'import', '--help']).then(
    r => /--format/.test(r.stdout + r.stderr),
    e => /--format/.test((e.stdout ?? '') + (e.stderr ?? '')),
  );
  if (native) {
    const result = await run(['pcb', 'import', '--format', importer, '--report-format', 'json',
      '--report-file', join(directory, 'conversion.json'), '--output', target, source]);
    return { engine: 'KiCad CLI', notes: result.stderr.trim().slice(0, 1500) };
  }
  const python = process.env.KICAD_PYTHON || (process.platform === 'linux' ? '/usr/bin/python3' : 'python3');
  const result = await runImportCommand(python, [converter, format, source, target], directory, signal);
  return { engine: 'KiCad pcbnew', notes: (result.stdout + '\n' + result.stderr).trim().slice(0, 1500) };
}

function diagnostic(error) {
  const details = String(error.stderr ?? error.message).replace(/[\r\n]+/g, ' ').trim();
  return details.slice(0, 400) || 'The native operation failed.';
}

export async function runImport(filename, bytes, destination, signal) {
  if (typeof filename !== 'string' || filename.length > 200 || !bytes.length || bytes.length > importLimit) {
    throw new Error('Choose a design file up to 8 MiB.');
  }
  const packageFormat = detectPackage(filename, bytes);
  if (packageFormat) return runDesignPackage(packageFormat, filename, bytes, destination, runImport, signal);
  const detected = detectImport(filename, bytes.subarray(0, 8192).toString('utf8'));
  if (detected === 'unsupported') throw new Error('Unsupported import. Choose Brodus JSON, linear SPICE, KiCad PCB or schematic, Altium PcbDoc, or EAGLE XML BRD.');
  if (detected === 'copperlab' && JSON.parse(bytes.toString('utf8'))?.format === 'brodus-library') {
    return runDesignPackage('brodus-library', filename, bytes, destination, runImport, signal);
  }
  if (['copperlab', 'spice'].includes(detected)) return importEditable(filename, bytes.toString('utf8'));
  if (detected === 'kicad-schematic' && /\(\s*sheet\s/i.test(bytes.toString('utf8'))) {
    throw new Error('This import accepts one self-contained schematic. Open hierarchical projects directly in KiCad.');
  }
  if (detected === 'eagle-board') {
    const text = bytes.toString('utf8');
    const declaration = text.match(/<!DOCTYPE[^>]*>/i);
    if (/<!ENTITY\s/i.test(text) || (declaration && !/^<!DOCTYPE\s+eagle\s+SYSTEM\s+"eagle\.dtd"\s*>$/i.test(declaration[0]))) {
      throw new Error('The EAGLE XML contains an unsupported external document declaration.');
    }
  }
  return stageDirectory(destination, async directory => {
    const cli = process.env.KICAD_CLI || 'kicad-cli';
    const inputDir = join(directory, 'input');
    await mkdir(inputDir);
    const source = join(inputDir, 'original' + supported[detected]);
    await writeFile(source, bytes);
    const run = args => runImportCommand(cli, args, directory, signal);
    const version = await run(['version']).catch(error => {
      if (error.code === 'ENOENT') throw new Error('KiCad CLI is required for native CAD imports.');
      throw error;
    });
    const notes = [];
    const artifacts = [];
    let conversion = null;
    async function output(name, args, required = false) {
      try {
        await run(args);
        const metadata = await stat(join(directory, name));
        if (!metadata.isFile() || !metadata.size) throw new Error('The converter returned an empty file.');
        artifacts.push({ name, bytes: metadata.size });
      } catch (error) {
        if (signal?.aborted || required) throw new Error('Unable to generate ' + name + '. ' + diagnostic(error));
        notes.push(name + ' was unavailable. ' + diagnostic(error));
      }
    }
    if (detected === 'kicad-schematic') {
      const target = join(directory, 'design.kicad_sch');
      await writeFile(target, bytes);
      artifacts.push({ name: 'design.kicad_sch', bytes: bytes.length });
      await output('erc.json', ['sch', 'erc', '--format', 'json', '-o', join(directory, 'erc.json'), target], true);
      await output('schematic.pdf', ['sch', 'export', 'pdf', '-o', join(directory, 'schematic.pdf'), target]);
      await output('netlist.xml', ['sch', 'export', 'netlist', '--format', 'kicadxml', '-o', join(directory, 'netlist.xml'), target]);
      notes.push('This job processes a single uploaded schematic. Review missing child sheets or external project settings in KiCad.');
    } else {
      const board = join(directory, 'design.kicad_pcb');
      if (detected === 'kicad-board') await writeFile(board, bytes);
      else conversion = await convertBoard(detected, source, board, run, directory, signal).catch(error => {
        throw new Error('Board conversion failed. ' + diagnostic(error));
      });
      artifacts.push({ name: 'design.kicad_pcb', bytes: (await stat(board)).size });
      if ((await readdir(directory)).includes('conversion.json')) artifacts.push({ name: 'conversion.json', bytes: (await stat(join(directory, 'conversion.json'))).size });
      await output('drc.json', ['pcb', 'drc', '--format', 'json', '-o', join(directory, 'drc.json'), board], true);
      await output('preview.svg', ['pcb', 'export', 'svg', '--mode-single', '--fit-page-to-board',
        '--exclude-drawing-sheet', '--layers', 'F.Cu,B.Cu,F.SilkS,Edge.Cuts', '-o', join(directory, 'preview.svg'), board]);
      await output('board.step', ['pcb', 'export', 'step', '--board-only', '-o', join(directory, 'board.step'), board]);
      await output('ipc2581.xml', ['pcb', 'export', 'ipc2581', '-o', join(directory, 'ipc2581.xml'), board]);
      notes.push('Native DRC uses the available imported board settings. Review conversion warnings and original design rules before using any export.');
    }
    const reportName = detected === 'kicad-schematic' ? 'erc.json' : 'drc.json';
    const validation = JSON.parse(await readFile(join(directory, reportName), 'utf8'));
    const findings = (validation.violations ?? []).length + (validation.unconnected_items ?? []).length
      + (validation.sheets ?? []).reduce((sum, sheet) => sum + (sheet.violations ?? []).length, 0);
    const manifest = { format: detected, source: basename(filename), sha256: sha256(bytes), kicad: version.stdout.trim(),
      conversion, artifacts, findings, notes };
    await writeFile(join(directory, 'manifest.json'), JSON.stringify(manifest, null, 2) + '\n');
    return manifest;
  }, signal);
}

export async function readIntegrationArtifact(root, id, name, offset = 0, length = 32768) {
  if (!/^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/.test(id) || !/^[a-z0-9_.-]+$/.test(name)) throw new Error('Invalid import or artifact identifier.');
  const directory = join(root, id);
  const manifest = JSON.parse(await readFile(join(directory, 'manifest.json'), 'utf8'));
  if (name !== 'manifest.json' && !manifest.artifacts.some(file => file.name === name)) throw new Error('Artifact not found in this import.');
  const file = await open(join(directory, name), 'r');
  try {
    const { size } = await file.stat();
    if (offset > size) throw new Error('Offset exceeds the artifact size.');
    const buffer = Buffer.alloc(Math.min(length, size - offset));
    const { bytesRead } = await file.read(buffer, 0, buffer.length, offset);
    const next = offset + bytesRead;
    return { name, offset, totalBytes: size, nextOffset: next < size ? next : null,
      encoding: 'base64', data: buffer.subarray(0, bytesRead).toString('base64') };
  } finally { await file.close(); }
}
