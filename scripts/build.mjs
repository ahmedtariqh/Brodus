import { readFile, writeFile, mkdir } from 'node:fs/promises';

const at = path => new URL('../' + path, import.meta.url);
const template = await readFile(at('index.html'), 'utf8');
const stylesheet = await readFile(at('src/style.css'), 'utf8');
const modules = ['model', 'simulate', 'export', 'draw', 'jobs', 'edits', 'router', 'cowork', 'import', 'reuse', 'kicad-library', 'cost', 'app'];
const code = await Promise.all(modules.map(async name => {
  const input = await readFile(at('src/' + name + '.js'), 'utf8');
  return input.replace(/^import .+;\r?\n/gm, '').replace(/^export /gm, '');
}));
const standalone = template
  .replace('<link rel="stylesheet" href="./src/style.css">', () => '<style>\n' + stylesheet + '\n</style>')
  .replace('<script type="module" src="./src/app.js"></script>', () => '<script>\n"use strict";\n' + code.join('\n') + '\n</script>');
await mkdir(at('dist'), { recursive: true });
await writeFile(at('dist/Brodus.html'), standalone);
console.log('Built dist/Brodus.html');
