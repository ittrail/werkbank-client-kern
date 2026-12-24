// Sammelt die Lizenztexte aller Rust-Pakete, die in der fertigen Bibliothek stecken: je Paket eine .txt und dazu liste.tsv (Name, Lizenz, Datei).
// Aufruf auf dem Mac: node bau/lizenzen.mjs <Ziel, z. B. aarch64-apple-ios> <Ordner>. Beide Bau-Skripte rufen das; ein Paket ohne Lizenztext hält den Bau an.
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const [target, out] = process.argv.slice(2);
if (!target || !out) throw new Error('Aufruf: node bau/lizenzen.mjs <Ziel> <Ordner>');
const root = path.resolve(import.meta.dirname, '..');
const run = (cmd, ...args) => execFileSync(cmd, args, { cwd: root, encoding: 'utf8', maxBuffer: 1 << 28 });
const own = (name) => fs.readFileSync(path.join(root, 'bau/lizenzen', name), 'utf8');

// Steht beides zur Wahl, nehmen wir das Kürzere. Was hier fehlt, ist nicht erlaubt (siehe deny.toml)
const LIKED = ['MIT', 'ISC', 'BSD-3-Clause', 'Zlib', 'Unicode-3.0', 'Apache-2.0', 'MPL-2.0'];
const SIGN = {
  MIT: /Permission is hereby granted, free of charge/, ISC: /Permission to use, copy, modify, and\/or distribute/, 'BSD-3-Clause': /Redistribution and use in source and binary forms/,
  Zlib: /This software is provided ['"]as-is['"]/, 'Unicode-3.0': /UNICODE LICENSE V3/i, 'Apache-2.0': /Apache License\s+Version 2\.0/, 'MPL-2.0': /Mozilla Public License/,
};

function licenseFiles(dir) {
  return fs.readdirSync(dir, { recursive: true }).map((f) => f.replaceAll('\\', '/')).filter((f) => /(^|\/)(licen[sc]e|copying|copyright|notice)[^/]*$/i.test(f) && !/(^|\/)(tests?|examples|benches)\//.test(f))
    .filter((f) => fs.statSync(path.join(dir, f)).isFile()).sort().map((f) => ({ name: f, text: fs.readFileSync(path.join(dir, f), 'utf8').replaceAll('\r\n', '\n').trim() }));
}

const meta = JSON.parse(run('cargo', 'metadata', '--format-version', '1', '--locked'));
const known = new Map(meta.packages.map((p) => [`${p.name} v${p.version}`, p]));
// Nur was auf dem Gerät läuft: keine Makros, keine Bauhelfer, nichts aus den Prüfungen
const used = [...new Set(run('cargo', 'tree', '--locked', '-p', 'werkbank-kern', '-e', 'normal,no-proc-macro', '--target', target, '--prefix', 'none', '-f', '{p}').split('\n').map((l) => l.split(' ').slice(0, 2).join(' ')).filter(Boolean))].sort();

const list = [];
const bad = [];
fs.rmSync(out, { recursive: true, force: true });
fs.mkdirSync(out, { recursive: true });
const write = (name, version, license, text) => {
  const twice = used.filter((u) => u.startsWith(`${name} `)).length > 1;
  const file = `${name}${twice ? `-${version}` : ''}.txt`;
  fs.writeFileSync(path.join(out, file), `${text.trim()}\n`);
  list.push([twice ? `${name} ${version}` : name, license, file]);
};
for (const id of used) {
  const p = known.get(id);
  if (!p) { bad.push(`${id}: nicht gefunden`); continue; }
  if (!p.source) continue;
  const head = `${p.name} ${p.version}\n${p.repository ?? `https://crates.io/crates/${p.name}`}\nLizenz: ${p.license}\n`;
  let files = licenseFiles(path.dirname(p.manifest_path));
  // Manche Pakete lassen den Text weg, obwohl er im gemeinsamen Repo steht: dann vom Geschwister
  if (!files.length) files = meta.packages.filter((q) => q.repository && q.repository === p.repository && q.license === p.license && q !== p).map((q) => licenseFiles(path.dirname(q.manifest_path))).find((f) => f.length) ?? [];
  // Oder von uns aus dem Repo des Pakets geholt; die MPL lautet überall gleich
  const spare = [`${p.name}.txt`, `${p.license}.txt`].find((f) => fs.existsSync(path.join(root, 'bau/lizenzen', f)));
  if (!files.length && spare) files = [{ name: spare, text: own(spare) }];
  const choices = p.license.replace('/', ' OR ');
  const parts = [];
  let license = p.license;
  if (/\bAND\b/.test(choices)) parts.push(...files);
  else {
    const pick = LIKED.filter((l) => choices.split(/\s+OR\s+/).includes(l)).find((l) => files.some((f) => SIGN[l].test(f.text)));
    if (pick) { license = pick; parts.push(...files.filter((f) => SIGN[pick].test(f.text)).slice(0, 1), ...files.filter((f) => /copyright|notice/i.test(f.name) && !SIGN[pick].test(f.text))); }
  }
  if (!parts.length) { bad.push(`${id}: ${p.license}, Dateien: ${files.map((f) => f.name).join(', ') || 'keine'}`); continue; }
  write(p.name, p.version, license, `${head}${license === p.license ? '' : `Hier benutzt unter: ${license}\n`}\n${parts.map((f) => (parts.length > 1 ? `---- ${f.name} ----\n\n${f.text}` : f.text)).join('\n\n')}`);
}

// Die Standardbibliothek bringt selbst Pakete mit. Kommt mit einer neuen Rust-Version eines dazu, fehlt es im Text
const std = own('rust-standardbibliothek.txt');
const inTree = /^(core|alloc|std|std_detect|test|getopts|proc_macro|sysroot|unwind|panic_\w+|profiler_builtins|rustc_std_workspace_\w+)$/;
for (const f of fs.readdirSync(run('rustc', '--print', 'target-libdir', '--target', target).trim())) {
  const name = /^lib(\w+)-[0-9a-f]+\.rlib$/.exec(f)?.[1];
  if (name && !inTree.test(name) && !new RegExp(`^${name}: `, 'm').test(std)) bad.push(`${name}: neu in der Rust-Standardbibliothek, fehlt in bau/lizenzen/rust-standardbibliothek.txt`);
}
write('rust-standardbibliothek', '', 'MIT', std);

if (bad.length) { console.error(`Lizenz fehlt:\n${bad.join('\n')}`); process.exit(1); }
fs.writeFileSync(path.join(out, 'liste.tsv'), `${list.map((l) => l.join('\t')).join('\n')}\n`);
console.log(`${list.length} Lizenzen für ${target}: ${Object.entries(Object.groupBy(list, (l) => l[1])).map(([k, v]) => `${v.length} ${k}`).join(', ')}`);
