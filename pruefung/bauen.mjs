// Packt die Gegenseite in eine Datei. Erwartet ../werkbank und ../werkbank-proxy neben diesem Repo, beide mit node_modules. WERKBANK=<Ordner> und
// WERKBANK_PROXY=<Ordner> nehmen einen anderen Stand; der Proxy baut sich dabei immer mit der Werkbank, die neben ihm liegt.
import fs from 'node:fs';
import { createRequire } from 'node:module';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url)), werkbank = path.resolve(process.env.WERKBANK ?? path.join(here, '../../werkbank')), proxy = path.resolve(process.env.WERKBANK_PROXY ?? path.join(here, '../../werkbank-proxy'));
const own = path.join(here, '../target/proxy'), pages = path.join(proxy, 'seiten');
// Der Proxy als eigener Prozess, aus denselben Quellen und mit denselben Einstellungen wie in seinem bauen.mjs, aber nach target/. Sein eigener Bau schriebe nach paket/:
// Ohne den Zugangscode des Benutzers stünde dort ein offener Proxy zur Auslieferung bereit, und mit ihm läse die Prüfung ein Geheimnis
fs.rmSync(own, { recursive: true, force: true });
await createRequire(path.join(proxy, 'package.json'))('esbuild').build({
  absWorkingDir: proxy, entryPoints: [path.join(proxy, 'src/start.ts')], outfile: path.join(own, 'start.cjs'), bundle: true, platform: 'node', format: 'cjs', target: 'node22', minifySyntax: true, legalComments: 'inline', logLevel: 'warning',
  define: { 'process.env.WS_NO_BUFFER_UTIL': '"1"', 'process.env.WS_NO_UTF_8_VALIDATE': '"1"' },
});
if (fs.existsSync(pages)) fs.cpSync(pages, path.join(own, 'seiten'), { recursive: true, filter: (f) => !f.endsWith('webpruefung.json') });
const { build } = createRequire(path.join(werkbank, 'package.json'))('esbuild');
const guard = path.join(werkbank, 'src/kern/fragen.ts'); // erst ab 1.3
for (const name of ['gegenseite', 'vektoren']) await build({
  entryPoints: [path.join(here, `${name}.ts`)], outfile: path.join(here, `../target/${name}.mjs`), bundle: true, platform: 'node', format: 'esm', target: 'node22', sourcemap: 'inline', logLevel: 'warning',
  define: { PROXY_START: JSON.stringify(path.join(own, 'start.cjs')), WERKBANK_PROVES: String(fs.existsSync(path.join(werkbank, 'src/remote/parting.ts'))),
    WERKBANK_TELLS: String(fs.readFileSync(path.join(werkbank, 'src/remote/host.ts'), 'utf8').includes('system: ')),
    WERKBANK_SUBMITS: String(/can: \[.*'submit'/.test(fs.readFileSync(path.join(werkbank, 'src/remote/host.ts'), 'utf8'))),
    WERKBANK_PLANS: String(/can: \[.*'plan'/.test(fs.readFileSync(path.join(werkbank, 'src/remote/host.ts'), 'utf8'))),
    WERKBANK_ASKS: String(fs.existsSync(guard)),
    WERKBANK_REFUSES: String(fs.readFileSync(path.join(werkbank, 'src/remote/host.ts'), 'utf8').includes('? { no }')),
    WERKBANK_OPENS: String(fs.readFileSync(path.join(werkbank, 'src/remote/hub.ts'), 'utf8').includes('standard?: Standard')) },
  // Was nur unter Windows, in Electron oder für echte Terminals gebraucht wird, liegt nicht neben diesem Bündel; hier ruft es niemand auf
  alias: { ...(fs.existsSync(guard) ? {} : { '@werkbank/kern/fragen': path.join(here, 'leer.cjs') }), '@werkbank': path.join(werkbank, 'src'), ...Object.fromEntries(['electron', 'node-pty', 'koffi'].map((m) => [m, path.join(here, 'leer.cjs')])) }, nodePaths: [path.join(werkbank, 'node_modules')],
  banner: { js: "import { createRequire as __r } from 'node:module'; globalThis.require ??= __r(import.meta.url); const require = globalThis.require;" },
});
