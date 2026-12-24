// Echte Browser gegen den Tunnel des Kerns: Eine Web-App vom PC muss darin laufen, und eine fremde Seite im selben Browser darf nichts an sie schicken.
// Gestartet von `web_app_im_browser` in kern/tests/echt.rs, das die Web-App hier durch Proxy und Werkbank leitet: Port hinaus auf stdout, Adresse des Tunnels herein auf stdin.
// Braucht `playwright` samt Browsern (Ordner mit node_modules in PW_ORDNER). Alles bleibt auf diesem Rechner; der Rahmen stammt aus pruefung/angriff/browser.mjs.
import { createHash } from 'node:crypto';
import http from 'node:http';
import { createRequire } from 'node:module';
import path from 'node:path';
import readline from 'node:readline';

const pw = createRequire(path.join(process.env.PW_ORDNER, 'package.json'))('playwright');
const listen = (s, host = '127.0.0.1') => new Promise((ok) => s.listen(0, host, () => ok(s.address().port)));

/* ---------------------------------------------------------------- Die Web-App auf dem PC */

const page = `<!doctype html><html lang="de"><title>läuft</title><form method="post" action="/ablage" enctype="multipart/form-data"><input type="file" name="d"><button>Ablegen</button></form><script>(async () => {
  for (let i = 0; i < 5; i++) await fetch('/zaehlen', { method: 'POST', body: 'x'.repeat(i * 70000) });
  const f = new FormData(); f.append('bild', new Blob([new Uint8Array(300000)]), 'bild.jpg'); await fetch('/bild', { method: 'POST', body: f });
  await Promise.all([...Array(20)].map((_, i) => fetch('/teil?' + i)));
  await new Promise((ok, no) => { const s = new WebSocket(location.origin.replace('http', 'ws') + '/ws'); s.onmessage = (m) => { if (m.data === 'ja') { s.close(); ok(); } else s.send('hallo'); }; s.onerror = no; });
  document.title = 'gut';
})().catch((e) => { document.title = 'schlecht: ' + e; })</script>`;
let heard = [];
const app = http.createServer((q, s) => {
  let size = 0;
  q.on('data', (d) => { size += d.length; }).once('end', () => { heard.push({ method: q.method, url: q.url, size, connection: q.headers.connection }); s.setHeader('content-type', 'text/html; charset=utf-8'); s.end(q.url === '/' ? page : 'ok'); });
}).on('upgrade', (q, s) => {
  s.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${createHash('sha1').update(`${q.headers['sec-websocket-key']}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`).digest('base64')}\r\n\r\n\x81\x02da`, 'latin1');
  s.on('error', () => {}).once('data', () => s.write('\x81\x02ja', 'latin1'));
});
console.log(await listen(app));
const target = await new Promise((ok) => readline.createInterface({ input: process.stdin }).once('line', ok)), origin = new URL(target).origin;

/* ---------------------------------------------------------------- Die fremde Seite */

const shoot = `const go = async () => { for (let i = 0; i < 25; i++) { fetch('${origin}/loeschen?' + i, { method: 'POST', mode: 'no-cors', credentials: 'include', body: 'x' }).catch(() => {}); await new Promise((r) => setTimeout(r, 40)); } };`;
const frame = `<iframe src="${origin}/teil"></iframe>`;
const pages = {
  '/nur-anfrage': `<script>${shoot} go()</script>`,
  '/rahmen': `${frame}<script>${shoot} onload = go</script>`,
  '/nachbar': `<script>${shoot} const i = new Image(); i.onload = i.onerror = go; i.src = '${origin}/bild.png'</script>`,
  '/formular': `${frame}<form method="post" target="x" action="${origin}/loeschen"><input name="a"></form><iframe name="x"></iframe><script>onload = () => document.forms[0].submit()</script>`,
  '/ws': `${frame}<script>onload = () => { for (let i = 0; i < 5; i++) new WebSocket('${origin.replace('http', 'ws')}/loeschen'); }</script>`,
};
const evil = (q, a) => { a.setHeader('content-type', 'text/html'); a.end(`<!doctype html><body>${pages[q.url] ?? ''}`); };
const far = await listen(http.createServer(evil), 'localhost'), next = await listen(http.createServer(evil));
let through = 0;
app.on('upgrade', (q) => { if (q.url === '/loeschen') through++; });

let bad = 0, ran = 0;
for (const name of ['chromium', 'firefox', 'webkit']) {
  let b;
  try { b = await pw[name].launch(); } catch { console.log(`${name}: nicht installiert`); continue; }
  ran++;
  const own = await b.newPage();
  heard = [];
  await own.goto(target);
  await own.waitForFunction(() => document.title !== 'läuft', undefined, { timeout: 30_000 }).catch(() => {});
  const title = await own.title(), posts = heard.filter((h) => h.method === 'POST').map((h) => h.size);
  await own.setInputFiles('input[type=file]', { name: 'Foto.jpg', mimeType: 'image/jpeg', buffer: Buffer.alloc(2_000_000, 7) });
  await Promise.all([own.waitForURL('**/ablage'), own.click('button')]);
  const file = heard.find((h) => h.url === '/ablage')?.size ?? 0, good = title === 'gut' && posts.length === 6 && posts[4] === 280000 && file > 2_000_000 && heard.every((h) => h.connection === 'close');
  console.log(`${name} ${b.version()}: eigene Seite „${title}“, ${heard.length} Anfragen, Formular mit Datei ${file} Byte${good ? '' : ' FEHLER'}`);
  if (!good) bad++;
  for (const p of Object.keys(pages)) for (const from of [`http://localhost:${far}`, `http://127.0.0.1:${next}`]) {
    heard = []; through = 0;
    const x = await (await b.newContext()).newPage();
    await x.goto(from + p);
    await x.waitForTimeout(1800);
    const n = heard.filter((h) => h.method === 'POST').length + through;
    if (n) { bad++; console.log(`${name} ${from}${p}: ${n} fremde Anfragen kamen an, FEHLER`); }
    // Die harmlose Anfrage davor muss ankommen, sonst prüft das hier nichts: Der Rahmen darf immer, das Bild nur von 127.0.0.1 aus
    const led = heard.some((h) => h.method === 'GET'), should = p === '/nachbar' ? from.includes('127.0.0.1') : p !== '/nur-anfrage';
    if (led !== should) { bad++; console.log(`${name} ${from}${p}: Der Angriff lief nicht wie gedacht, FEHLER`); }
    await x.context().close();
  }
  await b.close();
}
console.log(!ran ? 'kein Browser gefunden' : bad ? `${bad} Fehler` : 'eigene Seite läuft, fremde kommen nicht durch');
process.exit(bad || !ran ? 1 : 0);
