// Macht aus gestaltung/gestaltung.json die Dateien für beide Apps: gestaltung/swift/Gestaltung.swift und gestaltung/kotlin/Gestaltung.kt.
//   node bau/gestaltung.mjs             prüfen und schreiben
//   node bau/gestaltung.mjs --pruefen   nur prüfen, Fehler bei veralteten Dateien
// Liegt ../werkbank daneben, wird mit dem Desktop verglichen: Farben, Zeichen, Marken und Terminal dürfen nicht auseinanderlaufen.
import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import { fileURLToPath } from 'node:url';

const root = path.join(path.dirname(fileURLToPath(import.meta.url)), '..'), at = (...p) => path.join(root, ...p);
const g = JSON.parse(fs.readFileSync(at('gestaltung/gestaltung.json'), 'utf8')), wrong = [];
const text = (f) => fs.readFileSync(f, 'utf8');

/* ---------- Prüfen ---------- */
const light = (hex) => { const [r, gr, b] = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255).map((c) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4)); return 0.2126 * r + 0.7152 * gr + 0.0722 * b; };
const contrast = (a, b) => { const [x, y] = [light(a), light(b)].sort((p, q) => q - p); return (x + 0.05) / (y + 0.05); };
for (const [name, v] of Object.entries(g.farben)) if (v.length !== 2 || !v.every((c) => /^#[0-9A-F]{6}$/.test(c))) wrong.push(`Farbe ${name}: zwei Werte #RRGGBB, Tag und Nacht`);
let least = 99;
for (const [front, back] of g.kontrast) for (const [i, when] of ['Tag', 'Nacht'].entries()) {
  const c = contrast(g.farben[front][i], g.farben[back][i]);
  least = Math.min(least, c);
  if (c < 4.5) wrong.push(`${front} auf ${back} (${when}): Kontrast ${c.toFixed(2)}, WCAG AA verlangt 4,5`);
}
// Weiße Buchstaben auf jeder Marke
for (const [c, key] of g.marken) if (contrast(c, '#FFFFFF') < 4.5) wrong.push(`${key}: Kontrast zu Weiß ${contrast(c, '#FFFFFF').toFixed(2)}`);
const words = new Set(fs.readdirSync(at('texte/de')).flatMap((f) => Object.keys(JSON.parse(text(at('texte/de', f)))).map((k) => `${f.slice(0, -5)}.${k}`)));
for (const [, key] of [...g.marken, ...g.punkte]) if (!words.has(key)) wrong.push(`Text ${key} fehlt`);
for (const [n, d] of Object.entries(g.zeichen)) if (/[^MmLlHhVvCcAaZz\d\s.-]/.test(d)) wrong.push(`Zeichen ${n}: nur M L H V C A Z, das lesen beide Apps`);
// Schriften und Muster unverändert wie von den Herstellern, siehe gestaltung/README.md
const notes = text(at('gestaltung/README.md'));
for (const d of ['schriften', 'bilder']) for (const f of fs.readdirSync(at('gestaltung', d))) if (!notes.includes(`${f} | \`${crypto.createHash('sha256').update(fs.readFileSync(at('gestaltung', d, f))).digest('hex')}\``)) wrong.push(`${d}/${f}: Prüfsumme steht nicht in gestaltung/README.md`);

const desk = at('../werkbank/src/renderer');
if (fs.existsSync(desk)) {
  const css = text(path.join(desk, 'styles.css')), dash = (n) => '--' + n.replace(/[A-Z]/g, (c) => '-' + c.toLowerCase()), night = css.indexOf(':root[data-theme="nacht"]');
  const vars = (s) => Object.fromEntries([...s.slice(0, s.indexOf('}')).matchAll(/(--[a-z0-9-]+): (#[0-9A-Fa-f]{6});/g)].map((m) => [m[1], m[2].toUpperCase()]));
  const day = vars(css), dark = { ...day, ...vars(css.slice(night)) };
  for (const [n, [a, b]] of Object.entries(g.farben)) if (day[dash(n)] && (day[dash(n)] !== a || dark[dash(n)] !== b)) wrong.push(`${n}: Desktop hat ${day[dash(n)]} ${dark[dash(n)]}`);
  for (const n of Object.keys(day)) if (!Object.keys(g.farben).some((k) => dash(k) === n)) wrong.push(`${n} gibt es nur am Desktop`);
  // Diese zwei stehen hier ohne den Kurzbefehl S, der Umriss ist derselbe
  const icons = text(path.join(desk, 'icons.tsx')), theirs = [...icons.slice(icons.indexOf('{'), icons.indexOf('};')).matchAll(/(\w+): '([^']+)'/g)];
  for (const [, n, d] of theirs) if (!['eye', 'contacts'].includes(n) && g.zeichen[n] !== d) wrong.push(`Zeichen ${n} sieht am Desktop anders aus`);
  const term = text(path.join(desk, 'terminals.ts')), t = Object.fromEntries([...term.slice(term.indexOf('background: ')).matchAll(/(\w+): '(#[0-9A-Fa-f]{6})'/g)].map((m) => [m[1], m[2].toUpperCase()]));
  const ansi = ['black', 'red', 'green', 'yellow', 'blue', 'magenta', 'cyan', 'white'], names = [...ansi, ...ansi.map((c) => 'bright' + c[0].toUpperCase() + c.slice(1))];
  names.forEach((n, i) => { if (t[n] !== g.terminal.ansi[i]) wrong.push(`Terminalfarbe ${n}: Desktop hat ${t[n]}`); });
  for (const n of ['background', 'foreground', 'cursor', 'cursorAccent', 'selectionBackground']) if (t[n] !== g.terminal[n]) wrong.push(`Terminalfarbe ${n}: Desktop hat ${t[n]}`);
  const all = ['bits.tsx', 'Dialogs.tsx', 'RemotePane.tsx', 'styles.css', 'format.ts', '../shared/types.ts'].filter((f) => fs.existsSync(path.join(desk, f))).map((f) => text(path.join(desk, f)).toUpperCase()).join('\n');
  for (const [c, key] of [...g.marken, ...g.punkte]) if (c && !all.includes(c)) wrong.push(`${key} ${c} gibt es am Desktop nicht`);
} else console.log('Kein ../werkbank daneben, Vergleich mit dem Desktop entfällt');

/* ---------- Schreiben ---------- */
const head = 'Erzeugt von bau/gestaltung.mjs aus gestaltung/gestaltung.json, nicht von Hand ändern', hex = (c) => c.slice(1), colors = Object.entries(g.farben), glyphs = Object.entries(g.zeichen);
const note = (n) => (g.wozu[n] ? `${g.wozu[n]}` : '');
const swift = `// ${head}
import SwiftUI
import UIKit

/// Farben der Werkbank, Tag und Nacht. Namen und Werte wie am Desktop (\`renderer/styles.css\`)
extension Color {
${colors.map(([n, [a, b]]) => `${note(n) ? `  /// ${note(n)}\n` : ''}  static let ${n} = pair(0x${hex(a)}, 0x${hex(b)})`).join('\n')}

  /// Die zwölf Farben der Projektmarken, Reihenfolge wie \`Project.hue\`
  static let enamel: [Color] = [${g.marken.map(([c]) => `0x${hex(c)}`).join(', ')}].map { pair($0, $0) }

  private static func pair(_ day: UInt32, _ night: UInt32) -> Color {
    let d = UIColor(rgb: day), n = UIColor(rgb: night)
    return day == night ? Color(uiColor: d) : Color(uiColor: UIColor { $0.userInterfaceStyle == .dark ? n : d })
  }
}
extension UIColor {
  convenience init(rgb v: UInt32) { self.init(red: CGFloat(v >> 16 & 255) / 255, green: CGFloat(v >> 8 & 255) / 255, blue: CGFloat(v & 255) / 255, alpha: 1) }
}

/// Namen der Markenfarben zum Vorlesen, Reihenfolge wie \`Color.enamel\`
let hueKeys = [${g.marken.map(([, k]) => `"${k}"`).join(', ')}]
/// Punktfarben für PCs. Der Wert geht so an \`updatePeer\`; Gelb und Rot fehlen, die bedeuten hier schon etwas
let dotColors: [(hex: String, key: String)] = [${g.punkte.map(([c, k]) => `("${c}", "${k}")`).join(', ')}]

/// Farben des Terminals, in beiden Themen gleich
enum TermColors {
  static let background: UInt32 = 0x${hex(g.terminal.background)}, foreground: UInt32 = 0x${hex(g.terminal.foreground)}, cursor: UInt32 = 0x${hex(g.terminal.cursor)}, cursorText: UInt32 = 0x${hex(g.terminal.cursorAccent)}, selection: UInt32 = 0x${hex(g.terminal.selectionBackground)}
  /// Schwarz bis Weiß, dann dieselben acht hell
  static let ansi: [UInt32] = [${g.terminal.ansi.map((c) => `0x${hex(c)}`).join(', ')}]
}

enum Masse {
${Object.entries(g.masse).map(([n, [v, why]]) => `  /// ${why}\n  static let ${n}: CGFloat = ${v}`).join('\n')}
}

/// Eigener Zeichensatz: 16er-Raster, 1,5 Strich, eckige Enden wie bei einer Gravur
enum Glyph: String, CaseIterable, Sendable {
${glyphs.map(([n]) => `  case ${n}`).join('\n')}

  var d: String {
    switch self {
${glyphs.map(([n, d]) => `    case .${n}: "${d}"`).join('\n')}
    }
  }
  /// Runde statt eckiger Enden
  var round: Bool { ${g.rund.map((n) => `self == .${n}`).join(' || ')} }
}
`;
const kotlin = `// ${head}
package at.ittrail.werkbank.design

/** Farben der Werkbank als 0xAARRGGBB, Tag und Nacht. Namen und Werte wie am Desktop (\`renderer/styles.css\`) */
object Palette {
  class Set(
${colors.map(([n]) => `${note(n) ? `    /** ${note(n)} */\n` : ''}    val ${n}: Long,`).join('\n')}
  )
  val tag = Set(
${colors.map(([n, [a]]) => `    ${n} = 0xFF${hex(a)},`).join('\n')}
  )
  val nacht = Set(
${colors.map(([n, [, b]]) => `    ${n} = 0xFF${hex(b)},`).join('\n')}
  )
  /** Die zwölf Farben der Projektmarken, Reihenfolge wie \`Project.hue\` */
  val marken = longArrayOf(${g.marken.map(([c]) => `0xFF${hex(c)}`).join(', ')})
  /** Ihre Namen zum Vorlesen */
  val markenKeys = listOf(${g.marken.map(([, k]) => `"${k}"`).join(', ')})
  /** Punktfarben für PCs. Der erste Teil geht so an \`updatePeer\`; Gelb und Rot fehlen, die bedeuten hier schon etwas */
  val punkte = listOf(${g.punkte.map(([c, k]) => `"${c}" to "${k}"`).join(', ')})
}

/** Farben des Terminals, in beiden Themen gleich */
object TermColors {
  const val background = 0xFF${hex(g.terminal.background)}
  const val foreground = 0xFF${hex(g.terminal.foreground)}
  const val cursor = 0xFF${hex(g.terminal.cursor)}
  const val cursorText = 0xFF${hex(g.terminal.cursorAccent)}
  const val selection = 0xFF${hex(g.terminal.selectionBackground)}
  /** Schwarz bis Weiß, dann dieselben acht hell */
  val ansi = longArrayOf(${g.terminal.ansi.map((c) => `0xFF${hex(c)}`).join(', ')})
}

object Masse {
${Object.entries(g.masse).map(([n, [v, why]]) => `  /** ${why} */\n  const val ${n} = ${v}f`).join('\n')}
}

/** Eigener Zeichensatz: 16er-Raster, 1,5 Strich, eckige Enden wie bei einer Gravur */
object Glyphs {
  /** Runde statt eckiger Enden */
  val round = setOf(${g.rund.map((n) => `"${n}"`).join(', ')})
  val paths: Map<String, String> = mapOf(
${glyphs.map(([n, d]) => `    "${n}" to "${d}",`).join('\n')}
  )
}
`;
for (const [f, s] of [['gestaltung/swift/Gestaltung.swift', swift], ['gestaltung/kotlin/Gestaltung.kt', kotlin]]) {
  if (fs.existsSync(at(f)) && text(at(f)) === s) continue;
  if (process.argv.includes('--pruefen')) wrong.push(`${f} ist veraltet`); else { fs.writeFileSync(at(f), s); console.log(`${f} geschrieben`); }
}
if (wrong.length) { console.error(wrong.join('\n')); console.error(`${wrong.length} Fehler`); process.exit(1); }
console.log(`${colors.length} Farben, ${glyphs.length} Zeichen, kleinster Kontrast ${least.toFixed(2)}, alles in Ordnung`);
