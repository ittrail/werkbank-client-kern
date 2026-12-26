/** Schreibt Prüfwerte aus dem TypeScript-Code: node target/vektoren.mjs > leitung/pruefwerte.json. Danach prüft `cargo test` dagegen, auch ohne Werkbank daneben. */
import { randomBytes } from 'node:crypto';
import type { Duplex } from 'node:stream';
import { accessProof, createIdentity, deviceId, idFromBytes, isAccessCode, pack, signFor } from '@werkbank/remote/identity';
import { cleanName, createInvite, readLink, runInviter, runJoiner, writeLink } from '@werkbank/remote/pairing';
import { normalizeProxy } from '@werkbank/remote/protocol';
import { isRel, merge, safeName, split } from '@werkbank/remote/routes';
import { apply, blank, clean, COLLS, createDiffer } from '@werkbank/remote/sync';
import type { State } from '@werkbank/shared/types';
import { line } from '@werkbank/../test/leitung';

/** Zufall mit festem Anfang */
function dice(seed: number): (n: number) => number {
  let a = seed;
  return (n) => { a = (a + 0x6d2b79f5) | 0; let t = Math.imul(a ^ (a >>> 15), 1 | a); t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t; return ((t ^ (t >>> 14)) >>> 0) % n; };
}
const code = (f: () => unknown): unknown => { try { return { ok: f() }; } catch (e) { return { e: (e as { code?: string }).code ?? (e as { reason?: string }).reason ?? String(e) }; } };
/** Halbe Zeichen gibt es in Rust nicht; dort fallen sie beim Kürzen weg */
const whole = <T>(x: T): T => (typeof x === 'string' ? x.replace(/\p{Surrogate}/gu, '') : x) as T;
const hex = (b: Uint8Array): string => Buffer.from(b).toString('hex');
const a = createIdentity(), b = createIdentity();

/* Kopplung: ein ganzes Gespräch, wie es über die Leitung geht */
async function talk() {
  const invite = createInvite('https://proxy.example', a), pair = line(), sent = { a: Buffer.alloc(0), b: Buffer.alloc(0) }, seen: string[] = [];
  const spy = (d: Duplex, who: 'a' | 'b'): Duplex => { const w = d.write.bind(d) as (c: Buffer) => boolean; d.write = ((c: Buffer) => { sent[who] = Buffer.concat([sent[who], c]); return w(c); }) as typeof d.write; return d; };
  const ui = { code: (c: string, n: string) => { seen.push(c, n); }, confirmed: async () => true }, sec = (d: Duplex, peerId: string) => ({ socket: d as any, peerId, peerCert: '' });
  await Promise.all([runInviter(sec(spy(pair.a, 'a'), b.id), a, 'Büro-PC', invite, ui), runJoiner(sec(spy(pair.b, 'b'), a.id), b, 'Handy 🙂', invite, ui)]);
  return { secret: hex(invite.secret), a: a.id, b: b.id, fromA: hex(sent.a), fromB: hex(sent.b), digits: seen[0], names: [seen[1], seen[3]].sort() };
}

/* Links in allem, was Chat und Mail daraus machen */
const inv = { proxy: 'https://proxy.example', inviteId: '000102030405060708090a0b0c0d0e0f', secret: Buffer.alloc(32, 7), peerId: a.id }, plain = writeLink(inv), coded = writeLink({ ...inv, code: 'Werkstatt-7319!' }), own = writeLink({ ...inv, code: 'Werkstatt-7319!' }, 'werkbank');
const wrap = (s: string, n: number, by: string): string => s.replace(new RegExp(`(.{${n}})`, 'g'), `$1${by}`);
const links = [
  plain, coded, own, writeLink(inv, 'werkbank'), `Hallo, hier der Link: ${plain}. Bis gleich!`, `<${coded}>`, `**${plain}**`, `_${plain}_`, plain + '_', plain + 'x', plain + '-', wrap(plain, 60, '\r\n'), wrap(coded, 40, '\n  '), plain.replace('#', '%23'), coded.replace('#', '%23'),
  plain.replace('/koppeln', '/koppeln/'), plain.toUpperCase().replace(/#.*/, plain.slice(plain.indexOf('#'))), plain.slice(0, -1), coded.slice(0, -1), coded + ' und Text', coded + 'x', plain + ' ~ ungefähr', plain + ' ~D34Pvn1XZXJrc3RhdHQtNzMxOSE', plain + '~', plain + '~~', plain + '~kaputt',
  '\u200b' + wrap(plain, 20, '\u200b'), 'https://a.at/#x ' + plain, plain.replace('https', 'http'), plain.replace('proxy.example', 'localhost:8787').replace('https', 'http'), plain.replace('proxy.example', 'user:pw@proxy.example'), 'x'.repeat(19_900) + plain, 'x'.repeat(19_800) + ' ' + plain, '',
  'https://proxy.example/koppeln', 'https://proxy.example/koppeln#', plain.replace('#A', '#C'), plain.replace('#A', '#I'), plain.replace('#A', '#g'), plain.replace('/koppeln', '/anders'), '🙂🙂 ' + plain + ' 🙂', 'werkbank://koppeln/#' + plain.split('#')[1], writeLink({ ...inv, peerId: b.id }), 'http' + plain, plain + '\n' + writeLink({ ...inv, peerId: b.id }),
  writeLink({ ...inv, proxy: 'https://proxy.example:8443' }), writeLink({ ...inv, proxy: 'http://[::1]:8787' }), 'https://proxy.example/koppeln\u00a0#\u2003' + plain.split('#')[1],
].map((text) => ({ text, r: code(() => { const l = readLink(text, b.id); return { proxy: l.proxy, invite: l.inviteId, secret: hex(l.secret), peer: l.peerId, code: l.code ?? '' }; }) }));

const NAMES = ['Büro-PC', '  a \t b\n', 'e\u0301', 'a\u0301\u0302\u0303\u0304\u0305', '\u202eabc', 'x'.repeat(60), '🙂'.repeat(50), '\u3164', '\ue000a', 'a\u0000b', '\u0600x', ' '.repeat(5), 'a\u200db', 'ﬁ Ⅷ', '\u1160', 'Z̷̧̡̛͖̤̟̈́͗͑ͅalgo', '한글', '\u2028x\u2029', 'a' + ' '.repeat(80) + 'b', '\u{1f468}\u200d\u{1f469}', 'x'.repeat(39) + ' y'];
const FILES = ['a.txt', '..\\..\\x.lnk', 'Bild\u202egnp.exe', 'aux', 'AUX.txt', 'com1', 'COM¹.txt', 'com10', 'a/b', 'a<b>.txt', 'x.', 'x . ', '', '...', '.htaccess', 'x'.repeat(300) + '.png', 'x'.repeat(300), 'x'.repeat(250) + '.sehrlangeendung', '🙂'.repeat(200) + '.png', 'nul .txt', 'con\u00a0', 'a\u0001b', 'Datei?.md', 'lpt0', 'prn.a.b', 'x.' + 'e'.repeat(13), 'a\\', 'ä.ö',
  // Gezählt wird in Bytes: genau 255, knapp darüber, mit und ohne Endung, und was dann am Ende steht
  'ä'.repeat(127) + 'x', 'ä'.repeat(128), 'ä'.repeat(126) + 'x.ä', 'ä'.repeat(300) + '.jpeg', '€'.repeat(90) + '.png', 'äöü🙂'.repeat(60) + '.pdf', '🙂'.repeat(64), 'x'.repeat(253) + 'ä', 'x'.repeat(254) + 'ä', 'x'.repeat(250) + '.' + 'ä'.repeat(12), 'x'.repeat(252) + '. .' + 'y'.repeat(40),
  'con.' + 'x'.repeat(300), 'aux.' + 'ä'.repeat(124) + '.txt', 'a\u007fb', 'a\u0080\u009fb.txt', 'a\u00a0b', 'CONIN$', 'conout$.txt', 'conin$ .log', 'conin', 'x\u0085'];
const RELS = [...FILES, 'screenshots/1.png', 'a\\b\\c', '/a', 'a//b', '../x', 'C:\\x', 'x'.repeat(501), 'a/' + 'b'.repeat(200)];
const PROXIES = ['proxy.example', 'https://Proxy.Example/', 'http://proxy.example', 'ws://proxy.example:80', 'localhost:8787', 'http://localhost:8787/x?y', 'https://localhost', '127.0.0.5:1', 'http://127.0.0.5', '[::1]:9', 'a b', '', '  proxy.example ', 'ftp://x', 'user@proxy.example', 'https://u:p@x', 'https://proxy.example:443', 'proxy.example:8443', 'x'.repeat(301), 'https://', 'http://[::1]', 'bücher.example', '1.2.3.4', 'https://proxy.example:99999', '\u00a0proxy.example', 'http:/proxy.example', 'mailto:x@y', '0x7f.1', 'foo.localhost'];

/* Stände: Folgen von Unterschieden und was nach jedem herauskommt */
let serial = 0;
const T0 = 1_766_000_000_000, KIND = { sessions: 1, assets: 1, links: 1, sitebin: 1, contacts: 1, apps: 1, scripts: 1, meetings: 1, plans: 1 } as Record<string, number>;
const P = (n: number, at = T0) => ({ id: `c:\\projects\\p${n}`, name: `P${n}`, root: `C:\\Projects\\p${n}`, dirs: ['D:\\x'], hue: n % 12, mark: 'P' + (n % 10), pinned: false, hidden: false, lastActivity: at });
const MAKE: Record<string, (p: string, at: number, r: (n: number) => number) => object> = {
  sessions: (projectId, at, r) => ({ id: `s${++serial}`, projectId, cwd: projectId, title: `Sitzung ${r(1e6)} 🙂`, icon: '✳', lastPrompt: 'mach weiter', lastActivity: at + 0.5, createdAt: at - 1000, keep: !r(9), ...(r(3) ? {} : { live: { status: 'busy', where: 'hier', startedAt: at, statusAt: at, memMB: 12.5 }, ptyId: `t${serial}`, attention: { reason: 'waiting', at } }), ...(r(4) ? {} : { limit: { kind: r(2) ? 'five_hour' : 'seven_day', resets: at + r(1e6), at, ...(r(2) ? {} : { again: at + 0.5 }) } }) }),
  assets: (projectId, at, r) => ({ id: `f${++serial}`, projectId, name: `Datei ${serial}.png`, path: `${projectId}\\Datei ${serial}.png`, kind: 'image', by: 'claude', at, size: r(1e6) }),
  links: (projectId, at, r) => ({ id: `${projectId} https://a.at/${++serial}`, projectId, url: `https://a.at/${serial}`, title: `Seite ${r(99)}`, pinned: false, manual: !r(2), by: 'du', at }),
  sitebin: (projectId, at) => ({ id: `${projectId} x${++serial}`, projectId, name: `Seite ${serial}`, url: `https://x${serial}.sitebin.app/`, domains: ['a.at'], isProtected: false, hasPassword: false, editUrl: '', at, manual: false }),
  contacts: (projectId, _at, r) => ({ id: `k${++serial}`, projectId, name: `Name ${r(999)}`, role: '', company: '', email: 'a@b.at', phone: '', note: 'x' }),
  apps: (projectId) => ({ id: String(3000 + ++serial), projectId, port: 3000 + serial, url: `http://localhost:${3000 + serial}/`, title: 'App', process: 'node.exe' }),
  scripts: (projectId) => ({ projectId, dir: `${projectId}\\${++serial}`, name: 'dev', command: 'npm run dev' }),
  meetings: (projectId, at) => ({ id: `${projectId}\\m${++serial}`, projectId, name: `Meeting ${serial}`, dir: `C:\\m${serial}`, at, durationS: 5.5, audio: [{ kind: 'mic', file: 'a_mic.mp3', offsetS: 0.2 }], videos: [], shots: [{ id: '1', file: 'screenshots/1.png', annotated: '', t: 3, description: '' }], attention: [], transcript: '', linked: true }),
  plans: (projectId, at, r) => ({ id: `z${++serial}`, projectId, title: `Plan ${r(99)}`, prompt: 'mach\nweiter', time: '07:00', repeat: ['einmal', 'taeglich', 'werktags', 'woechentlich'][r(4)], days: r(2) ? [1, 5] : [], date: r(2) ? '2026-12-24' : '', on: !r(3), next: r(3) ? at + r(1e6) : 0,
    runs: Array.from({ length: r(4) }, () => ({ at, result: ['ausgelassen', 'gestartet', 'verpasst', 'fehlgeschlagen'][r(4)], ...(r(2) ? {} : { sessionId: 's1' }), ...(r(2) ? {} : { why: { k: 'plan.trust', p: { dir: 'C:\\x', n: r(9) } } }) })) }),
};
/** Nur die Sammlungen, die d anfasst; die anderen blieben, wie sie waren */
const only = (s: State, d: object): object => strip(Object.fromEntries([...COLLS.filter((c) => c in d).map((c) => [c, s[c]]), ['indexing', s.indexing]]));
/** Was es in Rust gar nicht gibt, zählt auch hier nicht */
function strip(s: any): object {
  if (s.sessions) s.sessions = s.sessions.map(({ live, ...x }: any) => (live ? { ...x, live: (({ pid: _p, ...l }) => l)(live) } : x));
  if (s.apps) s.apps = s.apps.map(({ pid: _p, ...x }: any) => x);
  return s;
}
function run(seed: number, steps: number) {
  const r = dice(seed), diff = createDiffer(), s: any = blank(), out: object[] = [];
  s.projects = Array.from({ length: 4 }, (_, i) => P(i, T0 - i * 1000));
  for (const c in KIND) s[c] = Array.from({ length: 2 + r(8) }, (_, i) => MAKE[c](s.projects[r(4)].id, T0 - i * 1000, r));
  let from = s, there = blank();
  for (let i = 0; i < steps; i++) {
    const d = diff(from);
    if (d) { there = apply(there, clean(JSON.parse(JSON.stringify(d)))); out.push({ d, after: only(there, d) }); }
    from = { ...from };
    for (const c of COLLS) {
      if (!r(2)) continue;
      const l: any[] = [...from[c]];
      for (let k = r(3); k > 0; k--) {
        const j = r(l.length + 1), x = l[j];
        if (x) l[j] = c === 'projects' ? { ...x, lastActivity: x.lastActivity + r(9) } : 'title' in x ? { ...x, title: x.title + '!' } : { ...x };
        if (!r(3) && c !== 'projects') l.splice(r(l.length + 1), 0, MAKE[c](from.projects[0].id, T0, r));
        if (!r(3) && l.length > 2) l.splice(r(l.length), 1 + r(2));
        if (!r(2) && l.length) l.splice(r(l.length), 0, ...l.splice(r(l.length), 1 + r(3)));
        if (!r(20)) l.reverse();
      }
      from[c] = l;
    }
    if (!r(4)) from.indexing = r(100) / 100;
    if (!r(3)) from.accounts = Array.from({ length: r(3) }, (_, i) => ({ id: 'ab'.repeat(4 + i), name: r(2) ? 'Team' : '', plan: 'Max', on: [''], limits: (['five_hour', 'seven_day'] as const).slice(r(2)).map((kind) => ({ kind, used: r(1000) / 10, resets: T0 + r(1e6), at: T0 - r(1e6) })) }));
  }
  return out;
}
/** Müll: Beide Seiten müssen dasselbe daraus machen */
const NASTY: unknown[] = [null, 0, -1, 1e308, '', 'x', 'x'.repeat(5001), '\0', '\x1b[31m', '__proto__', [], {}, [[]], [null], true, 'file:///C:/x', 'javascript:alert(1)', ' https://a.at', '../../x', 'CON', '@aaaaaaaaaa~x', 'mailto:a@b.at', 'https://a.at/ä', 2.5, 1e15, 'http://localhost:22/', { set: 5 }, ['a', 'b'], [5, 5], '23:59', '24:00', '2026-13-99', 'plan.past', [{ k: 'plan.past' }], [{ at: 1, why: { k: 'usage.x', p: { a: 1, b: [], 'c d': 2 } } }], { k: 'nix.da' }, { kind: 'five_hour', resets: 5 }];
function junk(seed: number, n: number) {
  const r = dice(seed), out: object[] = [], FIELDS = ['id', 'projectId', 'url', 'name', 'live', 'root', 'audio', 'at', 'port', 'title', 'hue', 'dirs', 'status', 'attention', 'domains', 'file', 'kind', 'by', 'lastActivity', 'keep', 'limit', 'resets', 'again', 'time', 'repeat', 'days', 'date', 'on', 'next', 'runs', 'result', 'why', 'k', 'p'];
  const make = (depth: number): unknown => { const k = r(5); return depth > 3 || k < 2 ? NASTY[r(NASTY.length)] : k === 2 ? Array.from({ length: r(4) }, () => make(depth + 1)) : Object.fromEntries(Array.from({ length: r(6) }, () => [FIELDS[r(FIELDS.length)], make(depth + 1)])); };
  let there = blank();
  for (let i = 0; i < n; i++) {
    const c = COLLS[r(COLLS.length)], base: any = c === 'projects' ? P(r(5)) : MAKE[c](P(r(5)).id, T0, r), del = [make(3), base.id ?? 'x'].filter(() => !r(2)), d: any = { [c]: { set: [{ ...base, ...(make(1) as object) }, make(1), base].slice(r(3)), del, order: r(2) ? make(1) : [[base.id ?? 'x', '']] }, ...(r(9) ? {} : { indexing: make(4) }) };
    there = apply(there, clean(JSON.parse(JSON.stringify(d))));
    out.push({ d, after: only(there, d) });
  }
  return out;
}

const K = 'abcdefghij', L = 'bcdefghijk', far = (id: string, k = K): string => `@${k}~${id}`;
const CALLS: [string, unknown[]][] = [
  ['openSession', [{ sessionId: far('s1'), cols: 80, rows: 24 }]], ['openSession', [{ sessionId: far('s1'), prompt: 'x', cols: 80, rows: 24, evil: 1 }]], ['openSession', [{ sessionId: far('s1'), cols: 1, rows: 24 }]], ['park', [[far('a'), far('b', L), far('c')]]], ['history', [far('s1')]], ['history', [far('s1'), 500]], ['history', [far('s1'), null]],
  ['usage', [K + 'x'.repeat(42), [1, 2.5, 3]]], ['usage', [K + 'x'.repeat(42), Array.from({ length: 401 }, (_, i) => i)]], ['usage', [K + 'x'.repeat(42), ['x']]], ['search', ['wort']], ['searchAnswers', ['wort']], ['setGoOn', [far('s'), true]], ['setGoOn', [far('s'), 1]], ['setPlan', [far('z'), false]], ['removePlan', [far('z')]],
  ...[{}, { id: far('z') }, { id: far('z', L) }, { time: '24:00' }, { repeat: 'nie' }, { days: [0] }, { days: [1, 2, 3, 4, 5, 6, 7, 1] }, { date: 'x'.repeat(11) }, { on: 1 }, { title: 'x'.repeat(201) }, { days: undefined, date: undefined }].map((x) => ['savePlan', [{ projectId: far('p'), title: '', prompt: 'x\ny', time: '07:00', repeat: 'woechentlich', days: [1, 7], date: '', on: true, ...x }]] as [string, unknown[]]),
  ['moveSession', [far('s'), far('p', L)]], ['moveSession', [far('s'), far('p')]], ['updateProject', [far('p'), { name: 'Neu', hue: 3 }]], ['folders', [{ peerId: K + 'x'.repeat(42) }, 'C:\\']], ['folders', [{ projectId: far('p') }, 'C:\\']], ['createProject', [{ name: 'X', root: far('C:\\Projects\\x') }]],
  ['saveLink', [{ projectId: far('p'), url: 'a.at/x' }]], ['saveLink', [{ id: far('l'), projectId: far('p'), url: 'javascript:alert(1)' }]], ['saveLink', [{ projectId: far('p'), url: 'http://a.at', title: 'T' }]], ['saveContact', [{ id: '', projectId: far('p'), name: 'N', role: '', company: '', email: '', phone: '', note: 'a\nb' }]], ['assetFile', [far('a'), far('s')]], ['assetFile', [far('a')]], ['setKeep', [far('s'), 'ja']], ['pinLink', [far('l'), true]], ['renameMeeting', [far('m'), 'x'.repeat(256)]],
];
const calls = CALLS.map(([method, args]) => ({ method, args, r: code(() => split(method, args, [K, L]).filter((c) => c.peer).map((c) => ({ peer: c.peer, args: JSON.parse(JSON.stringify(c.args)) })).sort((x, y) => (x.peer < y.peer ? -1 : 1))) }));
const REPLIES: [string, unknown][] = [
  ['usage', { since: 5, ready: 2, bars: [[1, 2, 3, 4, 5, 6], ['x', -1]], projects: [{ id: '', name: '', sum: [1] }, { id: 'p', name: 'P', sum: [1, 2, 3, 4, 5], evil: 1 }], sessions: [{ id: '', projectId: '', title: '', sum: [] }, { id: 's', projectId: 'p', title: 'S', sum: [1e300] }], models: [{ model: 'm', sum: [1] }] }], ['usage', { since: 5 }], ['usage', null],
  ['searchAnswers', [{ sessionId: 's', text: 'a\x1bb', at: 5, before: 0, exact: true }, { sessionId: 's', text: 'x'.repeat(600), at: 5, before: 2.4, exact: 1 }, { sessionId: '', text: 'x', at: 1, before: 1 }, { text: 'x' }, null]], ['searchAnswers', {}], ['savePlan', { ok: true, id: 'z' }], ['savePlan', { ok: true }], ['setPlan', { ok: true, x: 1 }], ['setGoOn', { ok: true }], ['setGoOn', null],
  ['openSession', { ok: true, ptyId: 'p1', x: 1 }], ['openSession', { ok: true, ptyId: 'p1', pasted: true }], ['openSession', { ok: true, ptyId: 'p1', pasted: 5 }], ['openSession', { ok: true }], ['openSession', 5], ['newSession', { ok: true, ptyId: 'p', sessionId: 's' }], ['history', { turns: [{ role: 'du', text: 'a\x1bb', at: 5 }, { role: 'x', text: 5 }, null], before: 0 }], ['history', {}], ['folders', { dir: 'C:\\', parent: '', dirs: ['a\x1b', 5] }], ['createProject', 'c:\\x'], ['createProject', ''], ['cwds', ['a', 5, 'b']], ['cwds', null], ['sitePassword', 'g\x07h'], ['removeMeeting', true], ['removeMeeting', 1], ['assetText', 'a\x1b'],
];
const replies = REPLIES.map(([method, value]) => ({ method, value, r: code(() => merge(method, [{ peer: K, value }])) }));

const sample = randomBytes(20);
process.stdout.write(JSON.stringify({
  ids: [Buffer.alloc(32), Buffer.alloc(32, 255), ...Array.from({ length: 5 }, () => randomBytes(32))].map((x) => ({ bytes: hex(x), id: idFromBytes(x) })),
  cert: { pem: a.cert, id: deviceId(a.cert) }, pack: { parts: ['a', '', 'ü', 'werkbank'], hex: hex(pack('a', '', Buffer.from('ü'), 'werkbank')) },
  signature: { cert: a.cert, purpose: 'proxy-anmeldung', data: ['proxy.example', 'A'.repeat(43), hex(sample)], sig: hex(signFor(a, 'proxy-anmeldung', ['proxy.example', 'A'.repeat(43), hex(sample)])) },
  access: { code: 'Werkstatt-7319!', host: 'proxy.example', nonce: 'A'.repeat(43), id: 'a'.repeat(52), proof: accessProof('Werkstatt-7319!', 'proxy.example', 'A'.repeat(43), 'a'.repeat(52)).toString('base64url') },
  codes: ['12345678', '1234567', 'x'.repeat(64), 'x'.repeat(65), 'mit leer zeichen', 'mit,komma', 'ümlaut-ist-nichts', '~!"§$%&/()='].map((c) => ({ c, ok: isAccessCode(c) })),
  talk: await talk(), me: b.id, links, names: NAMES.map((n) => ({ n, r: whole(cleanName(n)) })), files: FILES.map((n) => ({ n, r: whole(safeName(n)) })), rels: RELS.map((n) => ({ n, r: isRel(n) })), proxies: PROXIES.map((p) => { const r = normalizeProxy(p); return { p, r: r ?? null, host: r ? new URL(r).host : null }; }),
  runs: [run(1, 12), run(2, 12), run(3, 12), run(4, 12)], junk: junk(99, 120), calls, replies,
}) + '\n');
