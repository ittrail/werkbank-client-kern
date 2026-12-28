// Stellt TLS vor einen Proxy auf diesem Rechner, wie es vor dem echten steht, mit einer Prüfstelle, die nur für diesen Lauf entsteht. Für iOS und Android.
// Aufruf: node probe/tls.mjs <Port des Proxys> <Ordner>. Schreibt eine Zeile JSON: { stelle: <Pfad der Prüfstelle>, gut, abgelaufen, falsch, fremd: <Ports auf 127.0.0.1> }
//   gut         gültig, von der eigenen Prüfstelle
//   abgelaufen  dieselben Namen, seit gestern ungültig
//   falsch      gültig, aber für einen anderen Namen
//   fremd       gültig und mit richtigem Namen, aber von einer zweiten Prüfstelle, die niemand kennt
// SIGUSR2 lässt „gut“ ablaufen und beim nächsten Mal wieder gelten: So sieht es aus, wenn vor dem Proxy jemand das Erneuern vergisst.
// Unter Windows gibt es dieses Signal nicht. Wer das Skript aus Node mit „ipc“ startet, schickt stattdessen irgendeine Nachricht; es endet, wenn er die Leitung schließt.
// In den Ordner kommen private Schlüssel. Er gehört außerhalb jedes Repos und wird vorher und am Ende gelöscht; einen, der nicht von hier stammt, rührt das Skript nicht an.
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import path from 'node:path';
import tls from 'node:tls';

const [port, dir] = [Number(process.argv[2]), path.resolve(process.argv[3] ?? '')];
if (!port || !process.argv[3]) { console.error('Aufruf: node tls.mjs <Port des Proxys> <Ordner>'); process.exit(2); }
if (fs.existsSync(dir) && fs.readdirSync(dir).length && !fs.existsSync(path.join(dir, 'ssl.cnf'))) { console.error(`${dir} ist nicht leer und nicht von diesem Skript. Nichts gelöscht.`); process.exit(2); }
fs.rmSync(dir, { recursive: true, force: true });
fs.mkdirSync(dir, { recursive: true, mode: 0o700 });
const at = (f) => path.join(dir, f), openssl = (...a) => execFileSync('openssl', a, { cwd: dir, stdio: ['ignore', 'ignore', 'pipe'] });

// Apple und Android verlangen den Zweck serverAuth, den Namen als subjectAltName und höchstens 397 Tage
const leaf = (names) => `basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=serverAuth\nsubjectAltName=${names}\n`;
const mine = 'DNS:proxy.localhost,DNS:localhost,DNS:werkbank.test,IP:127.0.0.1,IP:10.0.2.2';
fs.writeFileSync(at('ssl.cnf'), `[ca]\ndefault_ca=a\n[a]\ndatabase=index.txt\nnew_certs_dir=.\nserial=serial\ndefault_md=sha256\npolicy=p\nunique_subject=no\n[p]\ncommonName=supplied\n[req]\nprompt=no\ndistinguished_name=n
[n]\nCN=Werkbank Probe\n[stelle]\nbasicConstraints=critical,CA:TRUE\nkeyUsage=critical,keyCertSign,cRLSign\nsubjectKeyIdentifier=hash\n[mein]\n${leaf(mine)}[anders]\n${leaf('DNS:anderswo.example')}`);
fs.writeFileSync(at('index.txt'), '');
fs.writeFileSync(at('serial'), `${Date.now().toString(16).padStart(12, '0')}\n`);

const EC = ['-newkey', 'ec', '-pkeyopt', 'ec_paramgen_curve:prime256v1', '-nodes'];
for (const s of ['stelle', 'fremde-stelle']) openssl('req', '-x509', '-config', 'ssl.cnf', '-extensions', 'stelle', ...EC, '-days', '30', '-subj', `/CN=Werkbank Probe ${s} ${Date.now()}`, '-keyout', `${s}.key`, '-out', `${s}.pem`);
openssl('req', '-new', '-config', 'ssl.cnf', ...EC, '-keyout', 'server.key', '-out', 'server.csr');
const day = (n) => new Date(Date.now() + n * 86_400_000).toISOString().slice(2, 19).replace(/[-:T]/g, '') + 'Z';
const issue = (name, by, kind, from, to) => {
  openssl('ca', '-batch', '-notext', '-config', 'ssl.cnf', '-extensions', kind, '-startdate', day(from), '-enddate', day(to), '-cert', `${by}.pem`, '-keyfile', `${by}.key`, '-in', 'server.csr', '-out', `${name}.pem`);
  return { key: fs.readFileSync(at('server.key')), cert: fs.readFileSync(at(`${name}.pem`)) };
};
const certs = { gut: issue('gut', 'stelle', 'mein', -2, 20), abgelaufen: issue('abgelaufen', 'stelle', 'mein', -20, -1), falsch: issue('falsch', 'stelle', 'anders', -2, 20), fremd: issue('fremd', 'fremde-stelle', 'mein', -2, 20) };

const out = { stelle: at('stelle.pem') }, servers = {};
for (const [name, c] of Object.entries(certs)) {
  const s = servers[name] = tls.createServer({ ...c, ALPNProtocols: ['http/1.1'] }, (a) => {
    const b = net.connect(port, '127.0.0.1');
    for (const x of [a, b]) x.setNoDelay(true).on('error', () => {});
    a.pipe(b).pipe(a); a.once('close', () => b.destroy()); b.once('close', () => a.destroy());
  }).on('tlsClientError', () => {}).listen(0, '127.0.0.1');
  await new Promise((ok) => s.once('listening', ok));
  out[name] = s.address().port;
}
let old = false;
const turn = () => { old = !old; servers.gut.setSecureContext(certs[old ? 'abgelaufen' : 'gut']); }, end = () => { fs.rmSync(dir, { recursive: true, force: true }); process.exit(0); };
process.on('SIGUSR2', turn); process.on('message', turn); process.once('disconnect', end);
for (const s of ['SIGINT', 'SIGTERM']) process.once(s, end);
console.log(JSON.stringify(out));
