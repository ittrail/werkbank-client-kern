// Packt vergleich.ts und schreibt die gewürfelten Fälle: node pruefung/angriff/vergleich.mjs <Startwert> <Anzahl> > target/angriff/faelle.jsonl
import { spawnSync } from 'node:child_process';
import { createRequire } from 'node:module';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url)), werkbank = path.resolve(here, '../../../werkbank'), out = path.resolve(here, '../../target/vergleich.mjs');
await createRequire(path.join(werkbank, 'package.json'))('esbuild').build({
  entryPoints: [path.join(here, 'vergleich.ts')], outfile: out, bundle: true, platform: 'node', format: 'esm', target: 'node22', logLevel: 'warning', alias: { '@shared': path.join(werkbank, 'src/shared') }, nodePaths: [path.join(werkbank, 'node_modules')], external: ['electron', 'node-pty', 'koffi'],
  banner: { js: "import { createRequire as __r } from 'node:module'; globalThis.require ??= __r(import.meta.url); const require = globalThis.require;" },
});
process.exit(spawnSync(process.execPath, ['--max-old-space-size=4096', out, ...process.argv.slice(2)], { stdio: 'inherit' }).status ?? 1);
