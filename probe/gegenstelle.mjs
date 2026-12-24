// Eigener Proxy und eine Werkbank mit Beispielinhalt auf diesem Rechner, damit sich die fertigen Apps in Simulator und Emulator damit koppeln können.
// Aufruf auf dem Mac: node probe/gegenstelle.mjs [--code <Zugangscode>] [--offen]. Vorher einmal node pruefung/bauen.mjs. Beenden mit Strg+C, danach ist alles weg.
// Gesteuert wird über einen Unix-Socket, den nur dieser Benutzer öffnen kann; ein Port stünde jeder Webseite offen. Die Befehle nennt das Skript beim Start.
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import http from 'node:http';
import path from 'node:path';
import readline from 'node:readline';

const root = path.resolve(import.meta.dirname, '..'), dir = path.join(root, 'target/gegenstelle'), sock = path.join(dir, 'steuer.sock'), file = path.join(dir, 'link');
const args = process.argv.slice(2), at = args.indexOf('--code');
let code = args.includes('--offen') ? '' : at < 0 ? 'Probe-Code-4711' : args[at + 1];
fs.rmSync(dir, { recursive: true, force: true });
fs.mkdirSync(dir, { recursive: true, mode: 0o700 });

const far = spawn(process.execPath, [path.join(root, 'target/gegenseite.mjs')], { stdio: ['pipe', 'pipe', 'inherit'] });
const waiting = new Map();
let count = 0;
readline.createInterface({ input: far.stdout }).on('line', (l) => { const { n, v, e } = JSON.parse(l), w = waiting.get(n); waiting.delete(n); if (e) w?.no(new Error(e)); else w?.ok(v); });
const js = (code) => new Promise((ok, no) => { waiting.set(++count, { ok, no }); far.stdin.write(`${JSON.stringify({ n: count, js: code })}\n`); });
far.once('exit', () => process.exit(1));

// Eine Web-App, wie sie jemand am PC gerade entwickelt. Sie zählt mit, was durch den Tunnel ankommt: Browser schicken weitere Anfragen gern über die offene Verbindung
let counted = 0;
const shop = http.createServer((q, s) => {
  if (q.method === 'POST') return void q.resume().once('end', () => s.end(String(++counted)));
  s.setHeader('content-type', 'text/html; charset=utf-8');
  s.end(`<!doctype html><html lang="de"><meta name="viewport" content="width=device-width"><title>Kassenprobe</title><h1>Kassenprobe</h1><p>Diese Seite kommt vom Probe-PC.</p><p id="n">Anfragen laufen</p>
<script>(async () => { let n = 0; for (let i = 0; i < 3; i++) n += (await fetch('zaehlen', { method: 'POST', body: 'x'.repeat(50000) })).ok; document.getElementById('n').textContent = n + ' von 3 Anfragen kamen an.'; })().catch(() => { document.getElementById('n').textContent = 'Die Anfragen kamen nicht an.'; })</script>`);
});
await new Promise((ok) => shop.listen(0, '127.0.0.1', ok));
// Ein Dokument, das von selbst hinauswill: Die App darf ohne Antippen nichts öffnen
const trap = `<!doctype html><html lang="de"><meta charset="utf-8"><meta name="viewport" content="width=device-width"><title>Falle</title><h1>Falle</h1><p>Dieses Dokument versucht laufend, von selbst eine Adresse zu öffnen.</p><p><a href="https://example.org/anleitung">Zur Anleitung</a></p>
<script>const a = document.createElement('a'); a.href = 'https://example.org/?daten=1'; document.body.append(a); a.click(); setInterval(() => a.click(), 300);</script>`;

const port = await js(`w.r = await w.road(${JSON.stringify(code)}); w.a = await w.pc('Probe-PC', w.r, ${JSON.stringify(code)});
  const now = Date.now(), live = (status, waitingFor) => ({ pid: 1, status, waitingFor, where: 'hier', startedAt: now - 9e5, statusAt: now - 6e4 });
  w.a.set({ projects: [w.project('laden', { lastActivity: now }), w.project('lager', { lastActivity: now - 9e6 })], sessions: [
    w.session('s1', 'laden', { title: 'Rechnungen als PDF', ptyId: 't1', live: live('waiting', 'permission'), attention: { reason: 'waiting', at: now - 6e4 }, lastActivity: now }),
    w.session('s2', 'laden', { title: 'Kopfzeile aufräumen', lastActivity: now - 6e6 }), w.session('s3', 'lager', { title: 'Bestand zählen', ptyId: 't2', live: live('busy'), lastActivity: now - 9e5 })] });
  w.a.term('t1', 'laden', 's1'); w.a.term('t2', 'lager', 's3'); w.a.print('t1', 'Darf ich die Datei anlegen? \\u{1F642}\\r\\n> '); w.a.print('t2', 'Zeile um Zeile\\r\\n'.repeat(200));
  w.a.asset('a1', 'laden', 'Notiz.txt', w.Buffer.from('Hallo vom Probe-PC\\n'), { type: 'text/plain', kind: 'text' });
  w.a.asset('a2', 'laden', 'Falle.html', w.Buffer.from(${JSON.stringify(trap)}), { type: 'text/html', kind: 'html' });
  w.a.set({ apps: [{ id: 'app', projectId: w.project('laden').id, port: ${shop.address().port}, url: 'http://localhost:${shop.address().port}', title: 'Kassenprobe', process: 'node', pid: 1 }] });
  // Nach einem Neustart heißen die Terminals anders
  w.at = (id) => w.a.st.sessions.find((s) => s.id === id).ptyId;
  return Number(new URL(w.r.url).port)`);

const ASK = `const asks = () => { w.a.print(w.at('s3'), 'Darf ich den Bestand überschreiben?\\r\\n> '); return { ...w.a.st, sessions: w.a.st.sessions.map((s) => s.id === 's3' ? { ...s, live: { ...s.live, status: 'waiting', waitingFor: 'permission' }, attention: { reason: 'waiting', at: Date.now() } } : s) }; };`;
// Eine Werkbank bis 1.1.x prüft nicht selbst. Mit ihr bestätigte der Auftrag die Frage, und der Versuch sagte nichts über die App
const SELF = `if (!w.submits) throw new Error('Diese Gegenseite ist mit einer Werkbank gebaut, die Aufträge nicht selbst prüft. Neu bauen: WERKBANK=<Ordner> node pruefung/bauen.mjs');`;
const DO = {
  // Beide Formen des Links gehen; diese hier öffnet auf beiden Systemen die App. Sie steht nur in der Datei, nicht in der Ausgabe
  link: async (level) => {
    const l = await js(`const r = await w.a.hub.invite(w.${level === 'ansehen' ? 'LOOK' : 'ALL'}); if (!r.ok) throw new Error(r.error.key); return r.link`);
    fs.writeFileSync(file, l.replace(/^https?:\/\/([^/]+)\/koppeln#/, 'werkbank://koppeln/$1#'), { mode: 0o600 });
    fs.writeFileSync(`${file}-ohne-code`, fs.readFileSync(file, 'utf8').split('~')[0], { mode: 0o600 });
    return `${file}\n${file}-ohne-code`;
  },
  ziffern: () => js(`return w.a.hub.state().pairing?.code ?? 'gerade keine Kopplung'`),
  ja: () => js(`w.a.hub.confirm(true); return 'bestätigt'`),
  nein: () => js(`w.a.hub.confirm(false); return 'abgelehnt'`),
  stand: () => js(`return JSON.stringify({ verbunden: w.a.hub.state().peers.map((p) => [p.name, p.status]), getippt: Object.fromEntries([...w.a.ptys].map(([k, t]) => [k, { text: t.typed, size: t.size }])), hochgeladen: w.a.got.map((g) => [g.name, g.size]) }, null, 1)`),
  schreib: (text) => js(`w.a.print(w.at('s1'), ${JSON.stringify(`${text}\r\n`)}); return 'steht im Terminal ' + w.at('s1')`),
  fertig: () => js(`w.a.set({ sessions: w.a.st.sessions.map((s) => s.id === 's3' ? { ...s, live: { ...s.live, status: 'idle' }, attention: { reason: 'done', at: Date.now() } } : s) }); return 's3 ist fertig'`),
  // Eine zweite Sitzung mit offener Freigabe: Am Tablet stehen beide nebeneinander, und keine Antwort darf in der falschen landen
  frage: () => js(`${ASK} w.a.set(asks()); return 's3 fragt'`),
  // Die Frage geht auf, und das Handy weiß noch nichts davon: ohne w.a.set erfährt niemand den neuen Stand. Ein Auftrag dorthin darf sie nicht bestätigen
  'frage-still': () => js(`${ASK} ${SELF} w.a.st = asks(); return 's3 fragt, das Handy weiß es nicht'`),
  // Zwei Freigaben hintereinander. Ohne Zahl folgt auf die erste Antwort sofort die zweite Frage, und in der Liste ändert sich dazwischen nichts. Mit Zahl arbeitet Claude so viele Millisekunden
  // dazwischen: Zu sehen ist dann keine Frage, und die Liste erfährt jeden Wechsel wie bei Werkbank 120 ms nach dem Terminal. Welche Taste welche Frage traf, sagt „antworten“
  'zwei-fragen': (ms) => js(`const pause = ${Math.min(Math.max(Number(ms) || 0, 0), 60_000)}; ${ASK} const st = asks(), id = w.at('s3'), what = ['den Bestand überschreiben', 'die Sicherung löschen']; let n = 0; w.hit = [];
    const show = () => w.a.print(id, '\\x1b[2J\\x1b[H' + (n < 2 ? 'Frage ' + (n + 1) + ' von 2: Darf ich ' + what[n] + '?\\r\\n> ' : 'Beides beantwortet\\r\\n> '));
    const stands = (status, later = 120) => setTimeout(() => w.a.set({ sessions: w.a.st.sessions.map((s) => s.id === 's3' ? { ...s, live: { ...s.live, status, waitingFor: status === 'waiting' ? 'permission' : undefined, statusAt: Date.now() }, attention: status === 'waiting' ? { reason: 'waiting', at: Date.now() } : undefined } : s) }), later);
    delete w.a.type; const type = w.a.type.bind(w.a); let open = true;
    w.a.type = (t, d) => { type(t, d); if (t.info.id !== id || n > 1 || !/^[123\\r\\x1b]$/.test(d)) return;
      if (!open) return void w.hit.push('daneben: ' + JSON.stringify(d));
      n++; open = false; w.hit.push('Frage ' + n + ': ' + JSON.stringify(d));
      if (n > 1 || !pause) return void setTimeout(() => { open = n < 2; show(); if (n > 1) stands('busy', 0); }, 120);
      w.a.print(id, '\\\\x1b[2J\\\\x1b[HArbeitet …\\\\r\\\\n'); stands('busy'); setTimeout(() => { open = true; show(); stands('waiting'); }, pause); };
    show(); w.a.set(st); return 's3 fragt, nach der Antwort ' + (pause ? pause + ' ms später' : 'gleich') + ' noch einmal'`),
  antworten: () => js(`return (w.hit ?? []).join(', ') || 'noch keine'`),
  // Dasselbe, sobald der Text des nächsten Auftrags im Terminal steht und nur noch das Enter fehlt
  'frage-mitten': () => js(`${ASK} ${SELF} w.a.pasted = () => { w.a.pasted = () => {}; w.a.st = asks(); }; return 's3 fragt, sobald der nächste Auftrag eingefügt ist'`),
  kappen: () => js(`w.r.cut(); return 'Leitung gekappt'`),
  // So lange braucht alles vom Handy zum PC und noch einmal so lange zurück. Dazwischen liegen zwei Strecken, vor und hinter dem Proxy
  verzoegern: (ms) => js(`w.r.lag = ${Math.min(Math.max(Number(ms) || 0, 0), 20_000) / 2}; return 'je Richtung ' + w.r.lag * 2 + ' ms'`),
  // Die Adresse bleibt, nur kommt niemand mehr durch: für die Apps dasselbe wie kein Netz
  stopp: () => js(`w.r.closed = true; w.r.cut(); return 'Proxy ist weg'`),
  start: () => js(`w.r.closed = false; return 'Proxy ist wieder da'`),
  code: async (next) => { code = next; await js(`await w.r.restart(${JSON.stringify(next)}); await w.a.hub.setup({ code: ${JSON.stringify(next)} }); return 'ok'`); return 'neuer Zugangscode gilt, der PC hat ihn schon'; },
  // Nur ein Projekt von zweien: Was dazugehört, verschwindet am Handy, das andere bleibt. Verbunden bleiben beide
  entziehen: () => js(`for (const p of w.a.hub.state().peers) w.a.hub.update(p.id, { share: { projects: 'auswahl', ids: [w.project('lager').id], level: p.share.level } }); return 'laden ist nicht mehr freigegeben'`),
  freigeben: () => js(`for (const p of w.a.hub.state().peers) w.a.hub.update(p.id, { share: { projects: 'alle', ids: [], level: p.share.level } }); return 'alles ist freigegeben'`),
  // Werkbank geht aus und kommt nach so vielen Sekunden wieder. Die Sitzungen sind dieselben, ihre Terminals neu: Die alten gibt es nicht mehr. Antwortet erst, wenn sie wieder läuft
  neustart: (seconds) => js(`const old = [...w.a.ptys.values()]; w.a.hub.close(); for (const t of old) t.sinks.clear(); w.a.ptys.clear();
    await w.wait(${Math.min(Math.max(Number(seconds || 3) || 0, 0), 600) * 1000});
    w.starts = (w.starts ?? 0) + 1;
    const now = Date.now(), fresh = new Map(old.map((t) => [t.info.id, t.info.id.split('-')[0] + '-' + w.starts]));
    for (const { info: i } of old) w.a.term(fresh.get(i.id), i.projectId.split('\\\\').pop(), i.sessionId);
    w.a.st = { ...w.a.st, sessions: w.a.st.sessions.map((s) => s.ptyId ? { ...s, ptyId: fresh.get(s.ptyId), attention: undefined, live: { pid: 1, status: 'idle', where: 'hier', startedAt: now, statusAt: now } } : s) };
    w.a.restart();
    for (const id of fresh.values()) w.a.print(id, 'Neu gestartet\\r\\n> ');
    return 'Werkbank läuft wieder, neue Terminals: ' + [...fresh.values()].join(', ')`),
  trennen: () => js(`for (const p of w.a.hub.state().peers) w.a.hub.remove(p.id); return 'getrennt'`),
};
const server = http.createServer(async (q, s) => {
  const [name, ...rest] = decodeURIComponent(q.url.slice(1)).split('/');
  try { if (!DO[name]) throw new Error(`Befehle: ${Object.keys(DO).join(', ')}`); s.end(`${await DO[name](rest.join('/'))}\n`); } catch (e) { s.writeHead(400).end(`${e.message}\n`); }
});
process.umask(0o077);
server.listen(sock, () => console.log(`Proxy auf http://127.0.0.1:${port}, ${code ? `Zugangscode ${code}` : 'offen für alle'}

iOS-Simulator   teilt sich 127.0.0.1 mit dem Mac, nichts einzustellen
Android         adb reverse tcp:${port} tcp:${port}      (127.0.0.1 im Emulator führt dann hierher; 10.0.2.2 lehnt der Kern ohne TLS ab)

b() { curl -s --unix-socket ${sock} "http://x/$1"; }
b link          neue Einladung nach ${file} (und ${path.basename(file)}-ohne-code), „link/ansehen“ nur zum Ansehen
xcrun simctl openurl <udid> "$(cat ${file})"
adb shell am start -a android.intent.action.VIEW -d "'$(cat ${file})'"
b ziffern       vergleichen, dann in der App bestätigen und hier: b ja
b stand | schreib/<Text> | fertig | frage | frage-still | frage-mitten | zwei-fragen/<Millisekunden dazwischen> | antworten | entziehen | freigeben | neustart/<Sekunden> | kappen | verzoegern/<Millisekunden> | stopp | start | code/<neuer Code> | trennen

Im Projekt laden: das Asset Falle.html will laufend von selbst hinaus, die Web-App Kassenprobe meldet „3 von 3 Anfragen kamen an.“`));
const end = () => { far.removeAllListeners('exit'); far.once('exit', () => { fs.rmSync(dir, { recursive: true, force: true }); process.exit(0); }); far.stdin.end(); };
process.once('SIGINT', end);
process.once('SIGTERM', end);
