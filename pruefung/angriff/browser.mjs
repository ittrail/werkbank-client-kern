// Sicherheitsprüfung: Kommt eine fremde Webseite durch den Tunnel einer Web-App? Echte Browser gegen den echten Code der Desktop-App (AppPorts in files.ts);
// der Kern der Mobil-Apps prüft nach denselben Regeln (kern/src/local.rs, `own`). Alles bleibt auf diesem Rechner.
// Beide Seiten liegen hier auf demselben Rechner. Von einer öffentlichen https-Seite aus stellen manche Browser noch eine Frage oder Sperre davor (Local Network Access, Mixed Content).
// Aufruf: node pruefung/angriff/browser.mjs [chromium|firefox|webkit …]; braucht ../werkbank (oder WERKBANK=<Ordner>) mit node_modules und `playwright` (Ordner in PW_ORDNER).
import fs from 'node:fs';
import http from 'node:http';
import net from 'node:net';
import { createRequire } from 'node:module';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url)), werkbank = path.resolve(process.env.WERKBANK ?? path.join(here, '../../../werkbank')), out = path.resolve(here, '../../target/files.mjs');
const browsers = process.argv.slice(2);
await createRequire(path.join(werkbank, 'package.json'))('esbuild').build({ entryPoints: [path.join(werkbank, 'src/remote/files.ts')], outfile: out, bundle: true, platform: 'node', format: 'esm', logLevel: 'warning', external: ['electron'] });
const { AppPorts } = await import(pathToFileURL(out));
const pw = createRequire(path.join(process.env.PW_ORDNER ?? werkbank, 'package.json'))('playwright');

const listen = (s, host = '127.0.0.1') => new Promise((ok) => s.listen(0, host, () => ok(s.address().port)));
// Die Web-App auf dem anderen PC: antwortet auf alles und hält Verbindungen offen, wie jeder Entwicklungsserver
let heard = [];
const app = http.createServer((q, a) => { heard.push({ method: q.method, url: q.url, origin: q.headers.origin, site: q.headers['sec-fetch-site'], mode: q.headers['sec-fetch-mode'] }); a.setHeader('content-type', 'text/html'); a.end('<p>App</p>'); });
const far = await listen(app);
const ports = new AppPorts(async (p, up) => { const s = net.connect(p, '127.0.0.1'); return up ? up.pipe(s) : s; });
const target = `http://127.0.0.1:${await ports.local(far)}`;

// Die fremde Seite: „localhost“ und „[::1]“ sind für Browser andere Websites als 127.0.0.1
const shoot = `const go = async () => { for (let i = 0; i < 25; i++) { fetch('${target}/loeschen?' + i, { method: 'POST', mode: 'no-cors', credentials: 'include', body: 'x' }).catch(() => {}); await new Promise((r) => setTimeout(r, 40)); } };`;
const frame = `<iframe src="${target}/"></iframe>`;
const pages = {
  '/nur-anfrage': `<script>${shoot} go()</script>`,
  '/rahmen': `${frame}<script>${shoot} onload = go</script>`,
  // Die Web-App eines anderen PCs, auch sie auf 127.0.0.1 und darum „same-site“: Ein GET ohne Origin darf durch und öffnet die Verbindung
  '/nachbar': `<script>${shoot} const i = new Image(); i.onload = i.onerror = go; i.src = '${target}/bild.png'</script>`,
  '/rahmen-zwei': `${frame}<script>onload = () => { const f = document.createElement('iframe'); f.src = 'http://[::1]:PORT/nur-anfrage'; document.body.append(f); }</script>`,
};
let six = 0;
const evil = (q, a) => { a.setHeader('content-type', 'text/html'); a.end('<!doctype html><body>' + (pages[q.url] ?? '').replace('PORT', six)); };
const one = await listen(http.createServer(evil), 'localhost');
six = await listen(http.createServer(evil), '::1');
const next = await listen(http.createServer(evil));

// Diese Seiten holen selbst etwas von der App. Kommt das nicht an, war gar kein Weg offen, und „0 fremde POST“ belegt nichts
const gets = { '/rahmen': '/', '/nachbar': '/bild.png', '/rahmen-zwei': '/' };
let open = 0, deaf = 0;
for (const name of browsers.length ? browsers : ['chromium', 'firefox', 'webkit']) {
  const b = await pw[name].launch();
  for (const p of Object.keys(pages)) {
    heard = [];
    const page = await (await b.newContext()).newPage();
    await page.goto(`${p === '/nachbar' ? `http://127.0.0.1:${next}` : `http://localhost:${one}`}${p}`);
    await page.waitForTimeout(2500);
    const through = heard.filter((h) => h.method === 'POST');
    const got = !gets[p] || heard.some((h) => h.method === 'GET' && h.url === gets[p]);
    if (through.length) open++;
    if (!got) deaf++;
    console.log(`${name} ${b.version()} ${p}: ${through.length} von 25 fremden POST kamen bei der App an${got ? '' : ', aber auch das erlaubte GET nicht'}`, through[0] ? JSON.stringify(through[0]) : '');
    await page.close();
  }
  await b.close();
}
console.log(open ? `OFFEN: ${open} Wege führen an der Prüfung vorbei` : deaf ? `UNGÜLTIG: Auf ${deaf} Seiten kam auch das Erlaubte nicht an` : 'dicht');
process.exit(open || deaf ? 1 : 0);
