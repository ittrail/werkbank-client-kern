// Prüft texte/{de,en} und schreibt kern/src/keys.txt, die Liste der Sätze, die der Kern den Apps nennen darf.
//   node bau/texte.mjs                      prüfen und Liste schreiben
//   node bau/texte.mjs --nutzung <app> …    dazu: Welche Schlüssel fehlen den Apps, welche nutzt niemand?
// Die Apps lesen die JSON-Dateien selbst (iOS zur Laufzeit, Android beim Bau), gleiches Format wie werkbank/src/shared/i18n: {name} bleibt bis zur Anzeige stehen, Mehrzahl {one, other} über n.
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.join(path.dirname(fileURLToPath(import.meta.url)), '..');
const wrong = [];
const read = (lang) => {
  const all = new Map(), dir = path.join(root, 'texte', lang);
  for (const f of fs.readdirSync(dir).sort()) {
    const src = fs.readFileSync(path.join(dir, f), 'utf8'), area = f.slice(0, -5), obj = JSON.parse(src);
    // Doppelte Schlüssel verschluckt JSON.parse; der zweite gewönne still
    if ((src.match(/^ {2}"/gm) ?? []).length !== Object.keys(obj).length) wrong.push(`${lang}/${f}: ein Schlüssel steht doppelt`);
    for (const [k, v] of Object.entries(obj)) all.set(`${area}.${k}`, v);
  }
  return all;
};
const de = read('de'), en = read('en');
const forms = (v) => (typeof v === 'string' ? { other: v } : v), holes = (s) => [...new Set([...s.matchAll(/\{(\w+)\}/g)].map((m) => m[1]))].sort().join();

// Hier stehen die Zeichen mit Absicht: einmal als Aufzählung verbotener Zeichen, einmal um einen Pfad, den Claude zu lesen bekommt
const quoted = ['main.nameInvalid', 'media.transcribePrompt'];
// Regeln für beide Sprachen und je Sprache. Der Bindestrich mit Leerzeichen als Satzbau und Sätze an „Sie“ gehören nicht in Werkbank
const rules = {
  both: [[/ [–—-] /, 'Gedankenstrich'], [/\.\.\./, 'drei Punkte statt …'], [/ {2}|^ | $/, 'Leerzeichen'], [/\p{Extended_Pictographic}/u, 'Emoji'], [/"/, 'gerade Anführungszeichen'], [/!/, 'Rufzeichen'], [/'/, 'gerader Apostroph']],
  de: [[/“[^“„]*”/, 'englische Anführungszeichen'], [/\b(Ihnen|Ihre?[mnrs]?)\b/, 'Sie statt Du'], [/diese[rnms]* PC\b(?! (darfst|lässt))/, '„dieser PC“ passt am Handy nicht'], [/\b([Aa]nklick|[Kk]lick|Maus|Explorer|Windows)/, 'Wort vom Desktop'], [/[^\s(]…/, 'vor … gehört ein Leerzeichen']],
  en: [[/[„]/, 'deutsche Anführungszeichen'], [/\bthis PC\b(?!( can't|’t| can’t|\. More))/i, '“this PC” passt am Handy nicht'], [/\b([Cc]lick|mouse|Explorer|Windows)\b/, 'Wort vom Desktop'], [/\s…$/, 'vor … kein Leerzeichen']],
};
for (const k of new Set([...de.keys(), ...en.keys()])) {
  const a = de.get(k), b = en.get(k);
  if (a === undefined || b === undefined) { wrong.push(`${k}: fehlt in ${a === undefined ? 'de' : 'en'}`); continue; }
  if ((typeof a === 'string') !== (typeof b === 'string')) wrong.push(`${k}: Mehrzahl nur in einer Sprache`);
  for (const [lang, v] of [['de', a], ['en', b]]) {
    const f = forms(v);
    if (typeof v !== 'string' && (Object.keys(v).sort().join() !== 'one,other' || !v.other.includes('{n}'))) wrong.push(`${k} (${lang}): Mehrzahl braucht one und other, other mit {n}`);
    for (const s of Object.values(f)) {
      if (!s) wrong.push(`${k} (${lang}): leer`);
      for (const [r, why] of [...rules.both, ...rules[lang]]) if (r.test(s) && !(why.startsWith('gerade A') && quoted.includes(k))) wrong.push(`${k} (${lang}): ${why}: ${s}`);
    }
  }
  if (holes(forms(a).other) !== holes(forms(b).other)) wrong.push(`${k}: Platzhalter ungleich: ${holes(forms(a).other)} / ${holes(forms(b).other)}`);
}

// Diese Worte liest man am PC neben dem QR-Code und sucht sie dann am Handy: Der Knopf zum Scanner heißt auf beiden Systemen genau so
for (const [k, d, e] of [['app.connect', 'PC verbinden', 'Connect a PC']]) if (de.get(k) !== d || en.get(k) !== e) wrong.push(`${k}: muss „${d}“ und “${e}” heißen, so nennt ihn der Desktop`);

const keys = [...de.keys()].sort().join('\n') + '\n', list = path.join(root, 'kern/src/keys.txt');
if (fs.readFileSync(list, 'utf8') !== keys) { fs.writeFileSync(list, keys); console.log('kern/src/keys.txt neu geschrieben'); }

const at = process.argv.indexOf('--nutzung');
if (at > 0) {
  const seen = new Map(), stars = new Set(), areas = [...new Set([...de.keys()].map((k) => k.split('.')[0]))].join('|');
  const walk = (d) => {
    for (const e of fs.readdirSync(d, { withFileTypes: true })) {
      if (/^(build|target|node_modules|Provisional|vorlaeufig|\..*)$/.test(e.name)) continue;
      const p = path.join(d, e.name);
      if (e.isDirectory()) walk(p);
      // Zusammengesetzte Schlüssel wie "dialogs.hue\(n)" zählen für alle mit diesem Anfang
      else if (/\.(swift|kt|rs)$/.test(e.name)) for (const m of fs.readFileSync(p, 'utf8').matchAll(new RegExp(`"(${areas})\\.([A-Za-z][A-Za-z0-9]*)(\\\\\\(|[$\{])?`, 'g'))) m[3] ? stars.add(`${m[1]}.${m[2]}`) : seen.set(`${m[1]}.${m[2]}`, path.relative(process.cwd(), p));
    }
  };
  for (const d of [path.join(root, 'kern/src'), path.join(root, 'leitung/src'), path.join(root, 'gestaltung'), ...process.argv.slice(at + 1)]) walk(d);
  // Diese Sätze nennt ein PC, wenn dort ein Aufruf scheitert; im Code der Apps kommen sie nicht vor
  const sent = /^main\.|^remote\.(err|relay|status)|^plan\.(notStopped|projectGone|tooMany|stillRunning|hidden|trust|silent|ended|failed)$/;
  for (const [k, f] of seen) if (!de.has(k)) wrong.push(`${k}: Text fehlt (${f})`);
  const idle = [...de.keys()].filter((k) => !seen.has(k) && !sent.test(k) && ![...stars].some((s) => k.startsWith(s)));
  console.log(`${seen.size} Schlüssel benutzt, ${idle.length} unbenutzt${idle.length ? ': ' + idle.join(' ') : ''}`);
}
if (wrong.length) { console.error(wrong.join('\n')); console.error(`${wrong.length} Fehler`); process.exit(1); }
console.log(`${de.size} Texte in Deutsch und Englisch, alles in Ordnung`);
