// Baut die Beispieldaten der Apps aus denen des Desktops (werkbank/src/renderer/demo.ts), damit beide dieselbe Welt zeigen.
// Am Handy gibt es keinen „eigenen“ PC: Was am Desktop dort liegt, gehört hier zu „Evas PC“. Zeiten stehen relativ zu jetzt, der Kern rechnet sie um.
// Aufruf (Node 22): node bau/demo.mjs [Ordner von werkbank]
import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { stripTypeScriptTypes } from 'node:module';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { pathToFileURL } from 'node:url';

const here = path.resolve(import.meta.dirname, '..'), desk = path.resolve(process.argv[2] ?? path.join(here, '../werkbank')), out = path.join(here, 'demo');
const CAN = ['submit', 'verbrauch', 'antworten', 'plan', 'agenten'], NOW = 1_800_000_000_000, TIMES = new Set(['lastActivity', 'createdAt', 'at', 'startedAt', 'statusAt', 'since', 'lastSeen', 'resets']);
const strip = (f) => stripTypeScriptTypes(readFileSync(path.join(desk, 'src', f), 'utf8')).replace(/^import .*$/gm, '');
// demo.ts läuft sonst im Browser und fragt nach Adresse und Sprache
const work = mkdtempSync(path.join(tmpdir(), 'wb-demo-')), file = path.join(work, 'demo.mjs');
writeFileSync(file, `const msg = (k, p) => ({ k, p });\n${['shared/peer.ts', 'shared/plan.ts', 'shared/suche.ts', 'renderer/demo.ts'].map(strip).join('\n')}\nexport { st, turns, screen, peers, working };`);
Date.now = () => NOW; globalThis.window = {};

const relative = (v) => (Array.isArray(v) ? v.map(relative) : v && typeof v === 'object' ? Object.fromEntries(Object.entries(v).filter(([, x]) => x !== undefined).map(([k, x]) => [k, TIMES.has(k) ? x - NOW : relative(x)])) : v);

// Der Büro-PC läuft unter Linux: Ordner mit Schrägstrich, und seine Terminals verhalten sich anders als unter Windows
const OFFICE = 'b'.repeat(52), linux = (v) => (Array.isArray(v) ? v.map(linux) : v && typeof v === 'object' ? Object.fromEntries(Object.entries(v).map(([k, x]) => [k, linux(x)]))
  : typeof v === 'string' && /c:\\projects\\(fuhrpark|vehicle-fleet)/i.test(v) ? v.replace(/c:\\projects\\/i, '/srv/').replaceAll('\\', '/') : v);

// Adressen und Namen, die am Desktop in beiden Sprachen gleich lauten. In den Bildern des Stores stünden sie sonst deutsch auf einer englischen Seite
const ENGLISH = Object.entries({
  'cable-car-control\\bericht': 'cable-car-control\\report', 'holz/farbtoene': 'wood/shades', '16mm-bildraten': '16mm-frame-rates', 'datenblatt/w120': 'datasheet/w120', 'modbus-register': 'modbus-registers', 'recht/seilbahnverordnung-2026': 'law/cableway-regulation-2026',
  'postgres-zeitreihen-partitionieren': 'postgres-partitioning-time-series', 'leitstand-muster.': 'control-room-sample.', 'leitstand-schulung.': 'control-room-training.', 'moser-entwurf.': 'moser-draft.', 'Katharina Beispiel': 'Katharina Sample', 'k.beispiel@': 'k.sample@', 'Jonas Muster': 'Jonas Example', 'j.muster@': 'j.example@',
});
const english = (v) => (Array.isArray(v) ? v.map(english) : v && typeof v === 'object' ? Object.fromEntries(Object.entries(v).map(([k, x]) => [k, english(x)])) : typeof v === 'string' ? ENGLISH.reduce((s, [de, en]) => s.replaceAll(de, en), v) : v);

for (const lang of ['de', 'en']) {
  globalThis.location = { search: `?lang=${lang}`, href: 'http://demo/' };
  const { st, turns, screen, peers, working, demoApi } = await import(`${pathToFileURL(file)}?${lang}`), l = (de, en) => (lang === 'de' ? de : en);
  const EVA = 'e'.repeat(52), own = (id) => (id && !id.startsWith('@') ? `@${EVA.slice(0, 10)}~${id}` : id);
  const mine = (x) => { const y = { ...x, id: own(x.id) }; for (const k of ['projectId', 'sessionId', 'ptyId']) if (y[k] !== undefined) y[k] = own(y[k]); return y; };
  const projects = st.projects.map((p) => (p.peer ? p : { ...mine(p), peer: EVA, level: 'arbeiten', offline: false }));
  const sessions = st.sessions.map((s) => {
    const y = mine(s);
    delete y.lost;
    // Die wartende Freigabe soll sich am Handy beantworten lassen; am Desktop läuft sie absichtlich in einem fremden Terminal
    if (y.id.endsWith('~demo-2')) y.live = { ...y.live, where: 'hier' };
    if (y.live?.where === 'hier' && !y.ptyId) y.ptyId = y.id.replace('demo-', 'demo-pty-');
    if (y.live) { y.live = { ...y.live }; delete y.live.pid; }
    return y;
  });
  const P = (id) => projects.find((p) => p.id.endsWith(id)).id, first = projects[0];
  // Was es am Handy nicht zu sehen gibt, die 3D-Modelle und ihre Nachbarn, bleibt am Desktop
  const assets = [...st.assets.filter((a) => !/^d(1[6-9]|20)$/.test(a.id)).map(mine),
    { id: own('d20'), projectId: first.id, name: l('Windlast nach Stütze.html', 'Wind load by tower.html'), path: `${first.root}\\${l('Windlast nach Stütze.html', 'Wind load by tower.html')}`, kind: 'html', by: 'claude', at: NOW - 35 * 60_000, size: 2_900 },
  ].sort((a, b) => b.at - a.at);
  const sites = st.sitebin.map(mine), meetings = st.meetings.map((m) => ({ ...mine(m), audio: m.audio.map((a) => ({ ...a, file: a.file.replace('.mp3', '.wav') })) }));
  // Kern und Apps kennen sie als Helper: from und to zählen ab dem Ende der Sitzung
  const helper = ({ at, until, ...a }) => ({ ...a, from: at - NOW, to: until - NOW }), said = (t) => ({ ...t, ago: NOW - t.at, at: undefined, agents: t.agents?.map(helper), assets: t.assets?.filter((id) => assets.some((a) => a.id === own(id))).map(own) });
  const session = { ...st.sessions[0], lastActivity: NOW }, talk = turns(session), template = talk.map((t, i) => ({ ...said(t), text: i === 2 ? '' : t.text }));
  st.sessions[0].lastActivity = NOW;
  const threads = {}, dig = async (a) => { if (threads[a.id]) return; const h = await demoApi.agentHistory(st.sessions[0].id, a.id); threads[a.id] = h.turns.map(said); for (const b of h.turns.flatMap((t) => t.agents ?? [])) await dig(b); };
  for (const a of [...talk.flatMap((t) => t.agents ?? []), working(session)]) await dig(a);
  const texts = {
    d6: l('# Windmesser anbinden\n\nDer W120 spricht **Modbus RTU** über RS-485, 19200 Baud, gerade Parität.\n\n| Register | Bedeutung | Einheit |\n|---|---|---|\n| 40001 | Windgeschwindigkeit | 0,1 m/s |\n| 40002 | Böe der letzten 10 s | 0,1 m/s |\n| 40003 | Richtung | Grad |\n\n## Umrechnung\n\nDie Anzeige braucht km/h:\n\n```ts\nconst kmh = (raw: number) => (raw / 10) * 3.6;\n```\n\n## Noch offen\n\n- Ab welcher Böe die Bahn langsamer fährt, legt die Betriebsleitung fest.\n- Der Sensor an Stütze 4 hängt im Lee. Dort zeigt er zu wenig.\n',
      '# Connecting the wind gauge\n\nThe W120 speaks **Modbus RTU** over RS-485, 19200 baud, even parity.\n\n| Register | Meaning | Unit |\n|---|---|---|\n| 40001 | Wind speed | 0.1 m/s |\n| 40002 | Gust in the last 10 s | 0.1 m/s |\n| 40003 | Direction | degrees |\n\n## Conversion\n\nThe display needs km/h:\n\n```ts\nconst kmh = (raw: number) => (raw / 10) * 3.6;\n```\n\n## Still open\n\n- The site manager decides at which gust the line slows down.\n- The sensor on tower 4 sits in the lee. It reads too low there.\n'),
    d7: l('Code;Bedeutung;Stufe;Verhalten\nE012;Seillage Stütze 4;Warnung;Fahrt mit halber Geschwindigkeit\nE013;Seillage Stütze 7;Warnung;Fahrt mit halber Geschwindigkeit\nE021;Wind über Grenzwert;Warnung;Ansage in den Kabinen\nE022;Böe über Grenzwert;Halt;Betriebsleitung entscheidet\nE034;Türkontakt Kabine;Halt;Kabine prüfen\nE051;Verbindung zur Bergstation;Warnung;Funk benutzen\nE060;Notstromtest fällig;Hinweis;Bis Monatsende erledigen\n',
      'Code;Meaning;Level;Behaviour\nE012;Rope position tower 4;Warning;Run at half speed\nE013;Rope position tower 7;Warning;Run at half speed\nE021;Wind above limit;Warning;Announcement in the cabins\nE022;Gust above limit;Stop;Site manager decides\nE034;Cabin door contact;Stop;Check the cabin\nE051;Link to the top station;Warning;Use the radio\nE060;Backup power test due;Note;Finish by the end of the month\n'),
    d11: l('# Regelwerk Absender\n\n1. Steht **Rechnung** im Betreff, geht die Nachricht nach `Buchhaltung`.\n2. Newsletter wandern nach zwei Wochen ins Archiv.\n3. Unbekannte Absender mit Anhang bleiben im Eingang und bekommen eine Marke.\n\nEine Regel gilt erst, wenn sie an den letzten 500 Nachrichten geprüft ist.\n', '# Sender rules\n\n1. If the subject says **invoice**, the message moves to `Accounting`.\n2. Newsletters go to the archive after two weeks.\n3. Unknown senders with an attachment stay in the inbox and get a mark.\n\nA rule only takes effect once it has been checked against the last 500 messages.\n'),
    d14: l('Rolle;Titel;Jahr;Dauer\n12;Hochwasser am Kai;1958;11 min\n17;Kirtag;1961;9 min\n23;Bau der Brücke;1963;24 min\n31;Hafen im Winter;1966;14 min\n32;Unbeschriftet;;6 min\n', 'Reel;Title;Year;Length\n12;Flood at the quay;1958;11 min\n17;Village fair;1961;9 min\n23;Building the bridge;1963;24 min\n31;Harbour in winter;1966;14 min\n32;Unlabelled;;6 min\n'),
  };
  const page = readFileSync(path.join(out, 'windlast.html'), 'utf8').replace(/\{\{(.*?)\|(.*?)\}\}/g, (_, de, en) => l(de, en));
  const eva = { id: EVA, name: l('Evas PC', "Eva's PC"), color: '', status: 'verbunden', since: NOW - 34 * 864e5, lastSeen: NOW, proxy: 'https://proxy.example.com', granted: { projects: 'alle', level: 'arbeiten', limits: true }, can: CAN };
  // Kein echter Proxy in den Beispielen: Niemand soll beim Ausprobieren dort landen
  const plain = ({ id, name, color, status, since, lastSeen, granted, can }) => ({ id, name, color, status, since, lastSeen, proxy: eva.proxy, granted, can, ...(id === OFFICE ? { system: 'linux' } : {}) });
  const data = (lang === 'en' ? english : (x) => x)(linux(relative({
    state: { projects: projects.sort((a, b) => b.lastActivity - a.lastActivity), sessions, assets, links: st.links.map(mine).sort((a, b) => b.at - a.at), sitebin: sites, contacts: st.contacts.map(mine), apps: st.apps.map(({ pid, ...a }) => mine(a)), scripts: st.scripts.map((s) => ({ ...s, projectId: own(s.projectId) })), meetings,
      // Wann sie das nächste Mal dran sind, rechnet der Kern aus: Es hängt an der Ortszeit
      plans: st.plans.map((p) => ({ ...mine(p), next: 0, runs: p.runs.map((r) => (r.sessionId ? { ...r, sessionId: own(r.sessionId) } : r)) })),
      accounts: st.accounts.map((a) => ({ ...a, on: a.on.map((id) => id || EVA) })) },
    peers: [eva, ...peers.map(plain)], turns: template, working: helper(working(session)), threads, screen, texts, page,
    meeting: await demoApi.meetingText('m1'),
  })));
  if (!data.state.projects.some((p) => p.id.endsWith('~/srv/fuhrpark'))) throw new Error('Der Büro-PC hat kein Projekt unter Linux mehr');
  if (!data.state.projects.some((p) => p.id === P('tischlerei-moser'))) throw new Error('demo.ts hat sich geändert, hier nachziehen');
  mkdirSync(path.join(out, 'dateien'), { recursive: true });
  writeFileSync(path.join(out, `${lang}.json`), JSON.stringify(data, null, 1) + '\n');
  // Einfache PDF-Seiten von Hand: So braucht es kein Werkzeug, und sie bleiben unter 3 KB
  writeFileSync(path.join(out, 'dateien', `schicht.${lang}.pdf`), pdf(l('Schichtprotokoll', 'Shift log'), l(['Datum:', 'Schicht von / bis:', 'Betriebsleitung:', 'Maschinist:'], ['Date:', 'Shift from / to:', 'Site manager:', 'Operator:']), l('Besondere Vorkommnisse', 'Incidents'), l('Unterschrift', 'Signature')));
  writeFileSync(path.join(out, 'dateien', `touren.${lang}.pdf`), pdf(l('Tourenplan', 'Tour plan'), l(['Montag: Lager, Linz, Wels', 'Dienstag: Lager, Steyr', 'Mittwoch: Werkstatt, Service am Kühlwagen', 'Donnerstag: Lager, Linz, Enns'], ['Monday: depot, Linz, Wels', 'Tuesday: depot, Steyr', 'Wednesday: workshop, reefer service', 'Thursday: depot, Linz, Enns']), l('Hinweise', 'Notes'), l('Disposition', 'Dispatch')));
  writeFileSync(path.join(work, `uebergabe.${lang}.html`), l('<h1>Übergabe Betriebsleitung</h1><p>Der neue Leitstand zeigt je Stütze nur die letzte Meldung. Ältere klappen beim Antippen auf.</p><h2>Vor der ersten Schicht</h2><ul><li>Quittieren mit dem eigenen Kürzel testen</li><li>Notstromtest eintragen</li><li>Liste der Störcodes ausdrucken</li></ul>', '<h1>Handover to the site manager</h1><p>The new control room shows only the latest alarm for each tower. Tap to unfold the earlier ones.</p><h2>Before the first shift</h2><ul><li>Test acknowledging with your own initials</li><li>Enter the backup power test</li><li>Print the list of fault codes</li></ul>'));
}
console.log(work);

function pdf(title, rows, second, sign) {
  const esc = (s) => s.replace(/[\\()]/g, '\\$&'), text = (x, y, size, font, s) => `BT /${font} ${size} Tf ${x} ${y} Td (${esc(s)}) Tj ET\n`;
  let c = `0.12 0.20 0.16 rg\n${text(56, 760, 26, 'B', title)}0.75 G 56 744 m 539 744 l S\n0.15 g\n`, y = 706;
  for (const r of rows) { c += text(56, y, 12, 'F', r) + `56 ${y - 9} m 539 ${y - 9} l S\n`; y -= 34; }
  c += text(56, y - 24, 14, 'B', second);
  for (let i = 0; i < 9; i++) c += `56 ${y - 62 - i * 30} m 539 ${y - 62 - i * 30} l S\n`;
  c += `360 90 m 539 90 l S\n${text(360, 76, 10, 'F', sign)}`;
  const obj = ['<</Type/Catalog/Pages 2 0 R>>', '<</Type/Pages/Kids[3 0 R]/Count 1>>', '<</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]/Contents 6 0 R/Resources<</Font<</F 4 0 R/B 5 0 R>>>>>>', '<</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding/WinAnsiEncoding>>', '<</Type/Font/Subtype/Type1/BaseFont/Helvetica-Bold/Encoding/WinAnsiEncoding>>', `<</Length ${c.length}>>stream\n${c}endstream`];
  let s = '%PDF-1.4\n'; const at = obj.map((o, i) => { const p = s.length; s += `${i + 1} 0 obj${o}endobj\n`; return p; }), start = s.length;
  s += `xref\n0 7\n0000000000 65535 f \n${at.map((p) => `${String(p).padStart(10, '0')} 00000 n \n`).join('')}trailer<</Size 7/Root 1 0 R>>\nstartxref\n${start}\n%%EOF\n`;
  return Buffer.from(s, 'latin1');
}
