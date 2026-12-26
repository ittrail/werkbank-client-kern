/**
 * Die andere Seite der Gegenprobe: echter Proxy und echte Werkbanken ohne Fenster, gesteuert vom Rust-Test. Nach dem Vorbild von werkbank/test/verbund.test.ts.
 * Jede Zeile auf stdin ist `{n, js}`, ein Stück JavaScript mit `w` (dieses Modul) in der Hand; die Antwort ist `{n, v}` oder `{n, e}`.
 */
import { execFileSync, spawn, type ChildProcess } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import net, { type AddressInfo } from 'node:net';
import os from 'node:os';
import path from 'node:path';
import readline from 'node:readline';
import tls from 'node:tls';
import { Readable } from 'node:stream';
import { Questions, type Asking } from '@werkbank/kern/fragen';
import { Hub, type HubOptions } from '@werkbank/remote/hub';
import { blank } from '@werkbank/remote/sync';
import type { HostApi, HostFile, TermSink } from '@werkbank/remote/types';
import { Refused } from '@werkbank/remote/routes';
import { PeerError } from '@werkbank/remote/wire';
import type { TermExit, TermInfo } from '@werkbank/shared/api';
import type { Asset, Project, Session, State } from '@werkbank/shared/types';

// Eine Werkbank kennt einen echten Proxy als Vorgabe. Von hier aus darf den niemand anwählen: Alles, was nicht auf diesem Rechner bleibt, beendet die Prüfung
const connect = net.Socket.prototype.connect;
net.Socket.prototype.connect = function (this: net.Socket, ...a: any[]) {
  const o = Array.isArray(a[0]) ? a[0][0] : a[0], host = typeof o === 'object' ? o.host : typeof a[1] === 'string' ? a[1] : undefined;
  if (!o?.path && !['127.0.0.1', '::1', 'localhost'].includes(host)) { console.error('Verbindung nach draußen verweigert'); process.exit(99); }
  return connect.apply(this, a as any);
} as typeof connect;

const root = fs.mkdtempSync(path.join(os.tmpdir(), 'wb-gegenseite-'));
let serial = 0;
const folder = (): string => { const d = path.join(root, String(++serial)); fs.mkdirSync(d); return d; };

/* ---------------------------------------------------------------- Netz */

/** Alles setzt bauen.mjs ein */
declare const PROXY_START: string, WERKBANK_PROVES: boolean, WERKBANK_TELLS: boolean, WERKBANK_SUBMITS: boolean, WERKBANK_PLANS: boolean, WERKBANK_REFUSES: boolean, WERKBANK_ASKS: boolean, WERKBANK_OPENS: boolean;
const START = PROXY_START;
const running = new Set<ChildProcess>();
async function freePort(): Promise<number> {
  const s = net.createServer().listen(0, '127.0.0.1');
  await new Promise((ok) => s.once('listening', ok));
  const { port } = s.address() as AddressInfo;
  await new Promise((ok) => s.close(ok));
  return port;
}
/** Der ausgelieferte Proxy als eigener Prozess, wie ihn der Container startet. Grenzen je IP sind höher, weil hier alles von 127.0.0.1 kommt. */
async function proxy(data: string, code: string, env: Record<string, string>): Promise<{ port: number; stop(): Promise<void> }> {
  const port = await freePort();
  const p = spawn(process.execPath, [START], { stdio: 'ignore', env: { PATH: process.env.PATH, SystemRoot: process.env.SystemRoot, ANMELDUNGEN_JE_MINUTE: '5000', ANWAHLEN_JE_MINUTE: '5000', ...env, PORT: String(port), DATEN_ORDNER: data, ZUGANGSCODE: code } });
  running.add(p);
  const gone = new Promise<void>((ok) => p.once('exit', () => { running.delete(p); ok(); }));
  await until(() => new Promise((ok) => { const c = net.connect(port, '127.0.0.1', () => { c.destroy(); ok(true); }).on('error', () => ok(false)); }));
  return { port, stop: async () => { p.kill('SIGTERM'); await gone; } };
}

/** Proxy mit einem Weiterleiter davor, der die Leitung kappen, sperren und drosseln kann. Die Adresse bleibt, auch wenn der Proxy dahinter neu startet. */
interface Road { url: string; count: number; /** Byte je Sekunde und Richtung, 0 = ungebremst */ rate: number; /** So viele Millisekunden ist alles unterwegs, je Strecke und Richtung. Zwischen Handy und PC liegen zwei Strecken */ lag: number; closed: boolean; /** nichts kommt mehr durch, aber auch kein Ende */ mute: boolean; /** Byte Richtung Client; nach cutAfter weiteren reißt alles */ down: number; cutAfter: number; cut(): void; /** Was jetzt offen ist, bleibt stumm offen, wie nach einem Wechsel des Netzes; Neues geht durch */ freeze(): void; restart(code?: string): Promise<void> }
async function road(code = '', env: Record<string, string> = {}): Promise<Road> {
  const data = folder();
  let run = await proxy(data, code, env);
  const socks = new Set<net.Socket>(), frozen = new WeakSet<net.Socket>();
  const r: Road = {
    url: '', count: 0, rate: 0, lag: 0, closed: false, mute: false, down: 0, cutAfter: 0, cut: () => { for (const s of socks) s.destroy(); }, freeze: () => { for (const s of socks) frozen.add(s); },
    restart: async (next = code) => { code = next; r.closed = true; r.cut(); await run.stop(); run = await proxy(data, code, env); r.closed = false; },
  };
  const flow = (from: net.Socket, to: net.Socket, down: boolean): void => {
    let at = 0;
    // Eine Schlange, damit auch nach einer geänderten Verzögerung nichts überholt
    const way: (() => void)[] = [];
    const later = (f: () => void): void => {
      const now = performance.now();
      if (!r.lag && !way.length) return f();
      at = Math.max(at, now + r.lag); way.push(f);
      setTimeout(() => way.shift()!(), at - now).unref();
    };
    from.on('data', (d) => {
      if (r.mute || frozen.has(from)) return;
      if (down) { r.down += d.length; if (r.cutAfter && (r.cutAfter -= Math.min(d.length, r.cutAfter)) === 0) { r.cut(); return; } }
      const go = (): void => { if (to.destroyed) return; if (!to.write(d)) { from.pause(); to.once('drain', () => from.resume()); } };
      if (!r.rate) return later(go);
      from.pause(); at = Math.max(at, performance.now()) + d.length / r.rate * 1000;
      setTimeout(() => { from.resume(); go(); }, at - performance.now()).unref();
    });
    from.on('error', () => {}).once('close', () => { socks.delete(from); later(() => to.destroy()); }).once('end', () => later(() => to.end()));
  };
  const srv = net.createServer({ allowHalfOpen: true }, (c) => {
    r.count++;
    if (r.closed) return void c.destroy();
    const u = net.connect(run.port, '127.0.0.1');
    for (const s of [c, u]) { s.setNoDelay(true); socks.add(s); }
    flow(c, u, false); flow(u, c, true);
  }).listen(0, '127.0.0.1');
  await new Promise((ok) => srv.once('listening', ok));
  r.url = `http://127.0.0.1:${(srv.address() as AddressInfo).port}`;
  return r;
}

/** Dasselbe Ziel hinter TLS, wie hinter Caddy oder nginx, mit einem Zertifikat, dem nur traut, wer es kennt */
async function withTls(r: Road): Promise<{ url: string; cert: string }> {
  const d = folder(), [conf, key, cert] = ['c.cnf', 'k.pem', 'c.pem'].map((f) => path.join(d, f));
  // Ohne eigene Angaben stellt openssl eine Zertifizierungsstelle aus, und die ist als Serverzertifikat ungültig
  fs.writeFileSync(conf, '[req]\nprompt=no\ndistinguished_name=n\nx509_extensions=e\n[n]\nCN=localhost\n[e]\nbasicConstraints=critical,CA:FALSE\nsubjectAltName=DNS:localhost\n');
  execFileSync('openssl', ['req', '-x509', '-config', conf, '-newkey', 'ec', '-pkeyopt', 'ec_paramgen_curve:prime256v1', '-nodes', '-days', '2', '-keyout', key, '-out', cert], { stdio: 'ignore' });
  const srv = tls.createServer({ key: fs.readFileSync(key), cert: fs.readFileSync(cert), ALPNProtocols: ['http/1.1'] }, (c) => {
    const u = net.connect(Number(new URL(r.url).port), '127.0.0.1');
    c.pipe(u); u.pipe(c); c.on('error', () => u.destroy()); u.on('error', () => c.destroy());
  }).listen(0, '127.0.0.1');
  await new Promise((ok) => srv.once('listening', ok));
  return { url: `https://localhost:${(srv.address() as AddressInfo).port}`, cert: fs.readFileSync(cert, 'utf8') };
}

/* ---------------------------------------------------------------- Ein PC */

interface Pty { info: TermInfo; text: string; sinks: Set<TermSink>; size: [number, number]; typed: string }
const project = (id: string, o: Partial<Project> = {}): Project => ({ id: `c:\\projects\\${id}`, name: id, root: `C:\\Projects\\${id}`, dirs: [], hue: 1, mark: id.slice(0, 2).toUpperCase(), pinned: false, hidden: false, lastActivity: 1000, ...o });
const session = (id: string, projectId: string, o: Partial<Session> = {}): Session => ({ id, projectId: `c:\\projects\\${projectId}`, cwd: `C:\\Projects\\${projectId}`, title: id, icon: '✳', lastPrompt: '', lastActivity: 1000, createdAt: 1, keep: false, ...o });
/** So viele Byte mit festem Muster, erst beim Lesen erzeugt */
function endless(size: number, want: (n: number) => void, from = 0): Readable {
  let at = from;
  return new Readable({ highWaterMark: 65536, read() { if (at >= size) return void this.push(null); const n = Math.min(65536, size - at), b = Buffer.allocUnsafe(n); for (let i = 0; i < n; i++) b[i] = (at + i) * 31 >> 3; at += n; want(n); this.push(b); } });
}

/** Der Hauptprozess, wie ihn die Gegenstellen sehen */
class Pc implements HostApi {
  st: State = blank();
  ptys = new Map<string, Pty>();
  calls: { viewer: string; method: string; args: any[] }[] = [];
  gone: string[] = [];
  files = new Map<string, { type: string; data: Buffer; endless?: number }>();
  made = 0;
  got: { project: string; name: string; size: number; hash: string }[] = [];
  toasts: string[] = [];
  /** Aufrufe dieser Methoden dauern so lange */
  slow = new Map<string, number>();
  /** Geschieht, sobald ein Auftrag eingefügt ist */
  pasted = (): void => {};
  /** Freigaben, die ein Enter erteilt hat */
  granted = 0;
  /** Der echte Wächter der Werkbank, sobald question() gerufen ist, und wer an welchem Strom zusieht */
  private guard?: Questions; private asking?: Asking; private viewers = new Map<TermSink, string>();
  private states = new Set<() => void>(); private infos = new Set<(t: TermInfo) => void>(); private exits = new Set<(e: TermExit) => void>();
  hub!: Hub;
  constructor(readonly name: string, readonly extra: object = {}, readonly dir = folder()) { this.make(); }
  /** Werkbank beenden und neu starten */
  restart(): void { this.hub.close(); for (const t of this.ptys.values()) t.sinks.clear(); this.make(); this.hub.start(); }
  make(o: Partial<HubOptions> = this.extra): void {
    this.hub = new Hub({
      dir: this.dir, cache: path.join(this.dir, 'cache'), version: '1.1.0', deviceName: this.name, api: this,
      encrypt: (t) => 'v1:' + Buffer.from(t).toString('base64'), decrypt: (b) => Buffer.from(b.slice(3), 'base64').toString(), times: { first: 40, max: 400 },
      on: { change: () => {}, termData: () => {}, termInfo: () => {}, termExit: () => {}, termSize: () => {}, toast: (_k, m) => this.toasts.push(typeof m === 'string' ? m : m.k), recorded: () => {} }, ...o,
    });
  }
  set(p: Partial<State>): void { this.st = { ...this.st, ...p }; for (const f of this.states) f(); }
  term(id: string, projectId: string, sessionId = ''): void {
    const t: Pty = { info: { id, kind: sessionId ? 'claude' : 'shell', sessionId, projectId: `c:\\projects\\${projectId}`, name: id, icon: '', exited: false }, text: '', sinks: new Set(), size: [80, 24], typed: '' };
    this.ptys.set(id, t);
    for (const f of this.infos) f(t.info);
  }
  /** Claude fragt etwas (oder nicht mehr). Die Gegenstelle erfährt es nach later Millisekunden */
  ask(on: boolean, later = 0): void {
    this.st = { ...this.st, sessions: this.st.sessions.map((s) => ({ ...s, live: { pid: 1, status: on ? 'waiting' : 'idle', where: 'hier', startedAt: 1, statusAt: 1 } as Session['live'] })) };
    if (later) setTimeout(() => this.set({}), later); else this.set({});
  }
  /** Claude stellt die n-te Frage, und sie steht auf dem Bildschirm; 0 = keine */
  question(id: string, n: number): void {
    this.guard ??= new Questions({ asking: () => this.asking, tell: (x) => { for (const s of this.ptys.get(x)!.sinks) s.asks?.(this.guard!.mark(x, this.viewers.get(s)!)); } });
    this.asking = n ? { stamp: `frage-${n}`, at: Date.now() } : undefined;
    this.guard.look(id); this.print(id, n ? `Frage ${n}?` : 'fertig');
  }
  /** Jedes Mal frisch aus dem Stand, auch wenn ihn noch niemand gemeldet bekam */
  private asks(t: Pty): boolean { return this.st.sessions.some((s) => s.id === t.info.sessionId && s.live?.status === 'waiting'); }
  private type(t: Pty, d: string): void { if (d === '\r' && this.asks(t)) this.granted++; t.typed += d; if (d.endsWith('\x1b[201~')) this.pasted(); }
  print(id: string, d: string): void { const t = this.ptys.get(id)!; t.text += d; this.guard?.output(id); for (const s of t.sinks) s.data(d); }
  exit(id: string, code: number): void { const t = this.ptys.get(id)!; t.info = { ...t.info, exited: true }; for (const s of t.sinks) s.end(code); for (const f of this.exits) f({ ptyId: id, sessionId: t.info.sessionId, code, early: false }); }
  asset(id: string, projectId: string, name: string, data: Buffer, o: { type?: string; kind?: Asset['kind']; endless?: number } = {}): void {
    this.files.set(id, { type: o.type ?? 'application/octet-stream', data, endless: o.endless });
    this.set({ assets: [...this.st.assets, { id, projectId: `c:\\projects\\${projectId}`, name, path: `C:\\Projects\\${projectId}\\${name}`, kind: o.kind ?? 'other', by: 'claude', at: 1, size: o.endless ?? data.length }] });
  }

  state(): State { return this.st; }
  onState(f: () => void) { this.states.add(f); return () => { this.states.delete(f); }; }
  onTermInfo(f: (t: TermInfo) => void) { this.infos.add(f); return () => { this.infos.delete(f); }; }
  onTermExit(f: (e: TermExit) => void) { this.exits.add(f); return () => { this.exits.delete(f); }; }
  async call(viewer: string, method: string, args: any[]): Promise<unknown> {
    if (method === 'terms') return [...this.ptys.values()].map((t) => t.info);
    this.calls.push({ viewer, method, args });
    if (this.slow.has(method)) await new Promise((r) => setTimeout(r, this.slow.get(method)));
    const t = this.ptys.get(args[0]);
    switch (method) {
      case 'write': if (t) { if (args[2]) this.guard?.check(args[0], viewer, args[2]); this.type(t, args[1]); this.guard?.typed(args[0], viewer); } return undefined;
      // Wie die Werkbank: nachsehen, einfügen, warten, noch einmal nachsehen, Enter
      case 'submit': {
        if (t?.info.kind !== 'claude') throw new Refused('fremd');
        if (this.asks(t)) throw new PeerError({ k: 'remote.errAsks' } as PeerError['msg']);
        if (args[1]) this.type(t, `\x1b[200~${args[1]}\x1b[201~`);
        await new Promise((r) => setTimeout(r, 300));
        if (this.asks(t)) return 'pasted';
        this.type(t, '\r');
        return 'sent';
      }
      case 'resize': if (t) { t.size = [args[1], args[2]]; for (const s of t.sinks) s.size(args[1], args[2]); } return undefined;
      case 'openSession': { const s = this.st.sessions.find((x) => x.id === args[0].sessionId)!; this.term('neu-' + s.id, s.projectId.split('\\').pop()!, s.id); return { ok: true, ptyId: 'neu-' + s.id }; }
      case 'newSession': return { ok: false, error: { k: 'main.folderGone', p: { dir: args[0].cwd } } };
      case 'park': return args[0].length;
      case 'search': return [{ sessionId: this.st.sessions[0]?.id ?? '', text: `${args[0]} auf ${this.name}`, at: this.name.length }];
      // Jeder PC findet dieselbe Stelle, der mit dem längeren Namen die jüngere
      case 'searchAnswers': return [{ sessionId: this.st.sessions[0]?.id ?? '', text: `… | **${args[0]}** auf \`${this.name}\``, at: this.name.length, before: 7, ...(this.name.length < 5 ? { exact: true } : {}) }];
      case 'setGoOn': { if (!this.st.sessions.find((s) => s.id === args[0])?.limit) return { ok: false, error: { k: 'plan.notStopped' } }; this.set({ sessions: this.st.sessions.map((s) => (s.id !== args[0] ? s : { ...s, limit: { ...s.limit!, again: args[1] ? s.limit!.resets + 1 : undefined } })) }); return { ok: true }; }
      case 'savePlan': { const p = { days: [], date: '', next: 0, runs: [], ...args[0], id: args[0].id ?? 'neu' }; this.set({ plans: [...this.st.plans.filter((x) => x.id !== p.id), p] }); return { ok: true, id: p.id }; }
      case 'setPlan': return { ok: false, error: { k: 'plan.past' } };
      case 'history': return { turns: [{ role: 'du', text: 'Frage 🙂', at: 5 }], before: 0 };
      // Jeder Abschnitt zählt seine Nummer, damit eine Verschiebung auffiele
      case 'usage': return { since: 1000, ready: 0.5, bars: args[1].slice(1).map((_: number, i: number) => [i + 1, 1, 2, 3, 4]),
        projects: [...this.st.projects.map((p) => ({ id: p.id, name: p.name, sum: [5, 1, 0, 0, 0] })), { id: '', name: '', sum: [2, 0, 0, 0, 0] }],
        sessions: this.st.sessions.map((s) => ({ id: s.id, projectId: s.projectId, title: s.title, sum: [1, 0, 0, 0, 0] })), models: [{ model: 'claude-opus-5-6', sum: [7, 1, 0, 0, 0] }] };
      case 'createProject': return args[0].root.toLowerCase();
      case 'assetFile': return this.st.assets.find((a) => a.id === args[0])!.path;
      case 'assetText': return 'Text mit halbem Zeichen: \ud83d Ende';
      case 'sitePassword': return 'geheim';
      default: return undefined;
    }
  }
  attach(viewer: string, ptyId: string, sink: TermSink): () => void {
    const t = this.ptys.get(ptyId)!;
    sink.size(...t.size); if (t.text) sink.data(t.text);
    t.sinks.add(sink); this.viewers.set(sink, viewer);
    if (this.guard) { this.guard.look(ptyId); sink.asks?.(this.guard.mark(ptyId, viewer)); }
    return () => { t.sinks.delete(sink); this.viewers.delete(sink); };
  }
  async file(_kind: string, id: string, rel?: string): Promise<HostFile | undefined> {
    const f = this.files.get(rel ? `${id}/${rel}` : id);
    if (f?.endless) return { type: f.type, size: f.endless, stream: (a = 0, b = f.endless! - 1) => endless(b + 1, (n) => { this.made += n; }, a) };
    return f && { type: f.type, size: f.data.length, stream: (a = 0, b = f.data.length - 1) => Readable.from([f.data.subarray(a, b + 1)], { objectMode: false }) };
  }
  async receive(projectId: string, name: string, body: NodeJS.ReadableStream): Promise<string> {
    const h = createHash('sha256'); let size = 0;
    for await (const d of body) { h.update(d as Buffer); size += (d as Buffer).length; }
    this.got.push({ project: projectId, name, size, hash: h.digest('hex') });
    return `C:\\Werkbank\\Assets\\${name}`;
  }
  async folders(dir: string) { return { dir, parent: '', dirs: dir ? [`${dir}Neu`] : ['C:\\', 'D:\\'] }; }
  viewerGone(v: string): void { this.gone.push(v); }
}

/** Ein PC, der von Anfang an nur diesen Proxy kennt. open = der Zugangscode, den seine Werkbank für ihn mitbringt; eine ältere kennt so etwas nicht */
async function pc(name: string, r: Road, code = '', open = ''): Promise<Pc> { const p = new Pc(name, open ? { standard: { proxy: r.url, code: open } } : {}); await p.hub.setup({ proxy: r.url, code }); return p; }
/** Kleiner Webserver auf diesem Rechner, das Ziel für Tunnel */
async function web(): Promise<number> {
  const s = net.createServer((c) => { c.on('error', () => {}); c.write('hallo\n'); c.pipe(c); }).listen(0, '127.0.0.1');
  await new Promise((ok) => s.once('listening', ok));
  return (s.address() as AddressInfo).port;
}
const wait = (ms: number): Promise<void> => new Promise((r) => setTimeout(r, ms));
async function until(ok: () => unknown, ms = 20_000): Promise<void> { for (const end = Date.now() + ms; !(await ok()); await wait(5)) if (Date.now() > end) throw new Error('nicht eingetreten: ' + String(ok).slice(0, 200)); }
const ALL = { projects: 'alle', ids: [], level: 'arbeiten' }, LOOK = { ...ALL, level: 'lesen' };

/** Prüfsumme des Musters aus endless() */
async function endlessHash(size: number): Promise<string> { const h = createHash('sha256'); for await (const d of endless(size, () => {})) h.update(d as Buffer); return h.digest('hex'); }

/** Wer von beiden Trennungen schon belegt */
const proves = { werkbank: WERKBANK_PROVES, proxy: fs.readFileSync(START, 'utf8').includes('beweis') };
const w: Record<string, unknown> = { proves, /** Nennt diese Werkbank ihr System und das Ende des Verlaufs? */ tells: WERKBANK_TELLS, /** Schickt sie Aufträge selbst ab? */ submits: WERKBANK_SUBMITS, /** Kennt sie Zeitpläne, das Weitermachen nach dem Limit und die Suche in Antworten? */ plans: WERKBANK_PLANS, /** Nennt sie Eingaben, die sie nicht annimmt? */ refuses: WERKBANK_REFUSES, /** Bindet sie Tasten an die Frage, die zu sehen war? */ asks: WERKBANK_ASKS, /** Bringt sie einen Zugangscode mit? */ opens: WERKBANK_OPENS, system: process.platform, endlessHash, withTls, road, pc, project, session, web, wait, until, ALL, LOOK, Buffer, net, sha: (b: Buffer) => createHash('sha256').update(b).digest('hex'), memory: () => process.memoryUsage().rss };
const Run = Object.getPrototypeOf(async () => {}).constructor as new (...a: string[]) => (w: unknown) => Promise<unknown>;
const lines = readline.createInterface({ input: process.stdin });
lines.on('line', (l) => {
  const { n, js } = JSON.parse(l) as { n: number; js: string };
  const say = (x: object): void => { process.stdout.write(JSON.stringify({ n, ...x }) + '\n'); };
  new Run('w', js)(w).then((v) => say({ v: v ?? null }), (e: Error) => say({ e: e?.stack ?? String(e) }));
});
const end = (): void => { for (const p of running) p.kill('SIGKILL'); fs.rmSync(root, { recursive: true, force: true }); process.exit(0); };
lines.once('close', end); process.once('SIGTERM', end);
