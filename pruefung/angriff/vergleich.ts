/** Sicherheitsprüfung: würfelt Eingaben, die knapp neben dem Erlaubten liegen, und schreibt je Zeile, was TypeScript daraus macht.
 *  `cargo test -p werkbank-leitung angriff::vergleich` liest sie über WB_VERGLEICH und muss dasselbe herausbekommen. Aufruf über vergleich.mjs. */
import { createHash } from 'node:crypto';
import { createIdentity, deviceId } from '../../../werkbank/src/remote/identity';
import { cleanName, readLink, writeLink } from '../../../werkbank/src/remote/pairing';
import { normalizeProxy, readFromProxy } from '../../../werkbank/src/remote/protocol';
import { isRel, safeName } from '../../../werkbank/src/remote/routes';
import { apply, blank, clean } from '../../../werkbank/src/remote/sync';

let a = Number(process.argv[2] ?? 1);
const count = Number(process.argv[3] ?? 20_000);
const dice = (n: number): number => { a = (a + 0x6d2b79f5) | 0; let t = Math.imul(a ^ (a >>> 15), 1 | a); t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t; return ((t ^ (t >>> 14)) >>> 0) % n; };
const pick = <T>(l: readonly T[]): T => l[dice(l.length)];
const bytes = (n: number): Buffer => Buffer.from(Array.from({ length: n }, () => dice(256)));
const code = (f: () => unknown): unknown => { try { return { ok: f() }; } catch (e) { return { e: (e as { code?: string }).code ?? 'wirft' }; } };
/** Halbe Zeichen gibt es in Rust nicht */
const half = /[\ud800-\udbff](?![\udc00-\udfff])|(?<![\ud800-\udbff])[\udc00-\udfff]/;

const SEEDS = ['\u200b', '\u202e', '\u00a0', '\u2028', '\ufeff', '\u0000', '\n', '\r', ' ', '.', '..', '/', '\\', ':', '%', '#', '~', '?', '@', '-', '_', '=', '+', '&', '🙂', 'ä', 'e\u0301', '\u0301', '\u200d', 'ﬁ', 'İ', 'ı', '\u2024', '\u2044', '\uff0f', '\uff0e', 'CON', 'nul', 'com¹', 'conout$', '\u009f', 'http://', 'https://', 'werkbank://', '//', '%23', '%2f', '0', '1', 'A', 'z', '127.0.0.1', 'localhost', '[::1]', ':443', ':80', ':0', ':65536', '0x7f000001', '127.1', '①', 'xn--', '\t', '\u007f', '\u0085', '\u3000', '\u180e', '\ue000', '\u{e0001}', '\u{1f1e6}'];
/** Verändert einen Text an ein paar Stellen */
function twist(s: string): string {
  let l = [...s];
  for (let k = dice(4); k > 0; k--) {
    const i = dice(l.length + 1), how = dice(5);
    if (how === 0) l.splice(i, 1 + dice(3)); else if (how === 1) l.splice(i, 0, pick(SEEDS)); else if (how === 2) l.splice(i, 1, pick(SEEDS)); else if (how === 3) l = [...l.slice(0, i), ...l.slice(dice(l.length + 1))]; else l.splice(i, 0, ...l.slice(i, i + dice(20)));
    l = [...l.join('')];
  }
  return l.join('');
}
const me = createIdentity(), other = createIdentity();
const link = (): string => {
  const o = { proxy: pick(['https://proxy.example', 'https://proxy.example:8443', 'http://localhost:8787', 'http://[::1]:9']), inviteId: bytes(16).toString('hex'), secret: bytes(32), peerId: pick([me.id, other.id, other.id, other.id]) };
  const access = dice(2) ? pick(['Werkstatt-7319!', '12345678', '~!"§$%&/()='.replace('§', '').replace(',', ''), 'x'.repeat(64)]) : undefined;
  const raw = writeLink(access ? { ...o, code: access } : o, dice(4) ? undefined : 'werkbank');
  return pick([raw, `Hier: ${raw} und dann`, raw.replace(/(.{40})/g, '$1\r\n'), raw.replace('#', '%23'), `<a href="${raw}">`, `${raw}${raw}`, `${raw} ${writeLink(o)}`]);
};
const NAMES = ['Büro-PC', 'a\u202eb', 'x'.repeat(41), '🙂'.repeat(41), 'Datei.png', '..\\..\\x.lnk', 'a/b/c', 'AUX.txt', 'com1', '.htaccess', 'screenshots/1.png', 'x'.repeat(260) + '.png', 'C:\\x', 'ä'.repeat(130) + '.jpeg', '🙂'.repeat(70) + '.png', 'äöü🙂'.repeat(30), 'x'.repeat(250) + 'ä.ö', 'x. '.repeat(100), 'CONIN$.txt', 'aux.' + '€'.repeat(90), 'nul', 'a . '];
const HOSTS = ['proxy.example', 'https://Proxy.Example/', 'localhost:8787', 'http://127.0.0.5', '[::1]:9', 'bücher.example', 'https://proxy.example:8443', 'http://[::1]', '1.2.3.4', 'ws://localhost', 'https://u:p@x.example', 'faß.example', 'http://127.1:5'];
const id = (): string => pick([me.id, other.id, 'a'.repeat(52), 'a'.repeat(51) + 'b', me.id.toUpperCase()]), b43 = (): string => pick(['A'.repeat(43), 'a_-'.repeat(14) + 'x', 'A'.repeat(42), 'A'.repeat(42) + '=', 'A'.repeat(42) + '\n']);
const num = (): unknown => pick([0, 1, 5, -1, 1.5, 2 ** 53 - 1, 2 ** 53, 1e300, '1', null, true]);
const talk = (): string => {
  const m = pick([{ t: 'frage', v: num(), nonce: b43() }, { t: 'willkommen' }, { t: 'da', ids: Array.from({ length: pick([0, 1, 3, 1000, 1001]) }, () => (dice(400) ? me.id : id())) }, { t: 'anwesend', id: id(), da: pick([true, false, 1, null]) }, { t: 'getrennt', id: id() }, { t: 'leitung', n: num(), id: id(), key: b43() }, { t: 'ok', n: num() }, { t: 'fehler', n: num(), code: pick(['offline', 'abgelehnt', 'x', 5]) }, { t: pick(['__proto__', 'constructor', 'toString', 5, null]) }]);
  const s = JSON.stringify(m);
  return dice(3) ? s : s.length > 2000 ? s : twist(s);
};
const HARD: unknown[] = [null, 0, -1, 1e308, '', 'x', 'x'.repeat(5001), '\0', '\x1b[31m', '__proto__', [], {}, [[]], true, 'file:///C:/x', 'javascript:alert(1)', 'JaVaScRiPt:alert(1)', ' https://a.at', 'https://a.at\\@b.at', 'https://a.at/\u202e', '../../x', 'CON', '@aaaaaaaaaa~x', 'mailto:a@b.at', 'tel:+43', 'data:text/html,x', 'intent://x#Intent;end', 'https://u:p@a.at', 2.5, 1e15, -0, 'http://localhost:22/', { set: 5 }, ['a', 'b'], [5, 5]];
const FIELDS = ['id', 'projectId', 'url', 'name', 'live', 'root', 'audio', 'at', 'port', 'title', 'hue', 'dirs', 'status', 'attention', 'domains', 'file', 'kind', 'by', 'lastActivity', 'keep', 'size', 'email', 'editUrl', 'icon'];
const make = (deep: number): unknown => { const k = dice(5); return deep > 3 || k < 2 ? pick(HARD) : k === 2 ? Array.from({ length: dice(4) }, () => make(deep + 1)) : Object.fromEntries(Array.from({ length: dice(6) }, () => [pick(FIELDS), make(deep + 1)])); };
const BASE: Record<string, object> = {
  projects: { id: 'p', name: 'P', root: 'C:\\p', dirs: [], hue: 1, mark: 'P', pinned: false, hidden: false, lastActivity: 5 }, sessions: { id: 's', projectId: 'p', cwd: 'p', title: 'S', icon: '', lastPrompt: '', lastActivity: 5, createdAt: 1, keep: false },
  assets: { id: 'a', projectId: 'p', name: 'x.png', path: 'x', kind: 'image', by: 'claude', at: 1, size: 5 }, links: { id: 'l', projectId: 'p', url: 'https://a.at/', title: 'T', pinned: false, manual: false, by: 'du', at: 1 },
  sitebin: { id: 'b', projectId: 'p', name: 'S', url: 'https://x.sitebin.app/', domains: [], isProtected: false, hasPassword: false, editUrl: '', at: 1, manual: false }, contacts: { id: 'k', projectId: 'p', name: 'N', role: '', company: '', email: 'a@b.at', phone: '', note: '' },
  apps: { id: 'w', projectId: 'p', port: 3000, url: 'http://localhost:3000/', title: 'A', process: 'node' }, meetings: { id: 'm', projectId: 'p', name: 'M', dir: 'C:\\m', at: 1, durationS: 1, audio: [{ kind: 'mic', file: 'a.mp3', offsetS: 0 }], videos: [], shots: [], attention: [], transcript: '', linked: true },
};
/** Felder, die Rust gar nicht führt */
const strip = (s: any): any => { for (const x of s.sessions) if (x.live) delete x.live.pid; for (const x of s.apps) delete x.pid; return s; };
const state = (): object => {
  const c = pick(Object.keys(BASE)), d = { [c]: { set: [{ ...BASE[c], ...(make(1) as object) }, { ...BASE[c], [pick(FIELDS)]: pick(HARD) }, make(1)].slice(dice(3)), ...(dice(2) ? { del: make(2) } : {}), ...(dice(2) ? { order: make(2) } : {}) }, ...(dice(9) ? {} : { indexing: make(4) }) };
  const raw = JSON.stringify(d), s = strip(apply(blank(), clean(JSON.parse(raw))));
  return { raw, c, r: s[c], indexing: s.indexing };
};
const cert = Buffer.from(other.cert.replace(/-----[^-]+-----|\s/g, ''), 'base64');

const out: string[] = [];
for (let i = 0; i < count; i++) {
  const l = twist(link()), n = twist(pick(NAMES)), h = twist(pick(HOSTS)), t = talk(), s = state(), c = Buffer.from(cert);
  for (let k = dice(3); k >= 0; k--) c[dice(c.length)] = dice(256);
  if (!half.test(l)) out.push(JSON.stringify({ k: 'link', v: l, r: code(() => { const x = readLink(l, me.id); return { proxy: x.proxy, invite: x.inviteId, secret: Buffer.from(x.secret).toString('hex'), peer: x.peerId, code: x.code ?? '' }; }) }));
  if (!half.test(n)) out.push(JSON.stringify({ k: 'name', v: n, clean: cleanName(n), safe: safeName(n), rel: isRel(n) }));
  // U+180E lehnt Node mit seinen Unicode-Tabellen in Rechnernamen ab, neuere lassen es weg. Das liegt nicht an Werkbank
  if (!half.test(h) && !h.includes('\u180e')) { const r = normalizeProxy(h); out.push(JSON.stringify({ k: 'proxy', v: h, r: r ?? null, host: r ? new URL(r).host : null })); }
  if (!half.test(t)) { const r = readFromProxy(t); out.push(JSON.stringify({ k: 'talk', v: t, r: r && r.t !== 'anruf' ? r : null })); }
  out.push(JSON.stringify({ k: 'state', ...s }));
  if (!(i % 10)) out.push(JSON.stringify({ k: 'cert', v: c.toString('hex'), r: code(() => deviceId(`-----BEGIN CERTIFICATE-----\n${c.toString('base64').replace(/(.{64})/g, '$1\n')}\n-----END CERTIFICATE-----\n`)) }));
}
process.stdout.write(JSON.stringify({ k: 'me', v: me.id, sum: createHash('sha256').update(out.join('')).digest('hex') }) + '\n' + out.join('\n') + '\n');
