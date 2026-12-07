//! `rp node-setup`: run RustPress as a host's "Node.js app" (Hostinger Business/Cloud, cPanel's
//! Node.js apps, Plesk…). The host starts `server.js` and sends the site's traffic to `$PORT`;
//! server.js starts `rp serve` on a private Unix socket, restarts it if it stops, and passes requests and
//! WebSockets through. Everything works as on a server (agents, realtime, plugins kept running).

const SERVER_JS: &str = r#"// RustPress as a Node.js app (written by `rp node-setup`). The host runs this file; it starts
// RustPress on a private socket and passes the site's requests (and WebSockets) to it.
'use strict';
const { spawn } = require('child_process');
const crypto = require('crypto');
const http = require('http');
const net = require('net');
const fs = require('fs');
const path = require('path');

// The program: RP_BIN, else the one rp-install.js put next to this file, else where `rp node-setup` ran.
const RP = process.env.RP_BIN || [path.join(__dirname, 'rp'), __RP__].find((p) => p && fs.existsSync(p));
// The site (settings, database, uploads): outside the app folder, so redeploys keep it.
const ROOT = process.env.RP_ROOT || __ROOT__ || path.join(require('os').homedir(), 'rustpress-site');
if (!RP) {
  console.error('RustPress program not found: run `npm install` (it downloads it) or set RP_BIN.');
  process.exit(1);
}
// File managers often drop the "executable" mark when they unpack an upload.
try { fs.accessSync(RP, fs.constants.X_OK); } catch (e) { try { fs.chmodSync(RP, 0o755); } catch (e2) {} }
fs.mkdirSync(ROOT, { recursive: true });

// One RustPress per site, even when the host runs several copies of this file: the first one
// starts it and records where it listens (with the secret RustPress requires on every request,
// so nothing else can use it); the others pass traffic to it.
const STATE = path.join(ROOT, '.rp-launcher.json');
// This copy's own id: process ids repeat (containers restart apps with the same one), so a state
// file is only another live copy's when its id differs from ours and it was refreshed lately.
const ME = crypto.randomBytes(8).toString('hex');
// What happened, for the host's log and rp-launcher.log in the site folder.
const LOG = path.join(ROOT, 'rp-launcher.log');
function log(msg) {
  const line = `${new Date().toISOString()} [${process.pid}] ${msg}\n`;
  process.stderr.write(line);
  try {
    if (fs.statSync(LOG).size > 262144) fs.renameSync(LOG, LOG + '.1');
  } catch (e) {}
  try { fs.appendFileSync(LOG, line, { mode: 0o600 }); } catch (e) {}
}
let upstream = null; // { socket, secret } once RustPress is listening
// RustPress listens on a Unix socket, not a port: some shared hosts refuse local TCP between
// processes, and a socket file only this account can open needs no port. In the site folder, else
// the home folder, else a temp folder only this account owns (a socket path has about 100 bytes).
const SOCK = (() => {
  const os = require('os');
  const tag = crypto.createHash('sha256').update(ROOT).digest('hex').slice(0, 12);
  const short = (p) => Buffer.byteLength(p) < 100;
  const inRoot = path.join(ROOT, '.rp.sock');
  if (short(inRoot)) return inRoot;
  const inHome = path.join(os.homedir(), '.rp-' + tag + '.sock');
  if (short(inHome)) return inHome;
  const dir = path.join(os.tmpdir(), 'rp-' + tag);
  try { fs.mkdirSync(dir, { mode: 0o700 }); } catch (e) {}
  const st = fs.lstatSync(dir);
  if (!st.isDirectory() || st.uid !== process.getuid() || (st.mode & 0o077)) throw new Error(dir + ' is not a private folder of this account');
  return path.join(dir, 'rp.sock');
})();
let child = null;
let mine = false;
let stopping = false;
let restarts = 0;

function alive(pid) {
  try { process.kill(pid, 0); return true; } catch (e) { return e.code === 'EPERM'; }
}
function readState() {
  try { return JSON.parse(fs.readFileSync(STATE, 'utf8')); } catch (e) { return null; }
}
function writeState(st) {
  const tmp = STATE + '.' + ME;
  fs.writeFileSync(tmp, JSON.stringify(Object.assign({ id: ME }, st)), { mode: 0o600 });
  fs.renameSync(tmp, STATE);
}
function fresh() {
  try { return Date.now() - fs.statSync(STATE).mtimeMs < 30000; } catch (e) { return false; }
}
// Become the launcher (create the state file first, so two copies can't both start RustPress),
// or follow the live one.
function claim() {
  if (mine) return;
  for (let i = 0; i < 2; i++) {
    try {
      fs.closeSync(fs.openSync(STATE, 'wx', 0o600));
      mine = true;
      start();
      return;
    } catch (e) {
      const st = readState();
      if (st && st.id && st.id !== ME && fresh() && alive(st.pid)) {
        upstream = st.socket ? { socket: st.socket, secret: st.secret } : null;
        return;
      }
      // Just created by another copy and not written yet: wait for it.
      try { if (!st && Date.now() - fs.statSync(STATE).mtimeMs < 5000) return; } catch (e2) {}
      // Left by a copy that is gone (or by an earlier life of this process): take over.
      log('taking over from a launcher that is no longer running');
      try { fs.unlinkSync(STATE); } catch (e2) {}
    }
  }
}


async function start() {
  upstream = null;
  writeState({ pid: process.pid });
  const secret = crypto.randomBytes(24).toString('hex');
  const env = Object.assign({}, process.env, { RP_PROXY_SECRET: secret, RP_EXIT_WITH_PARENT: '1' });
  delete env.PORT; // RustPress listens on its private socket, not the host's port
  // Tools RustPress runs (Claude Code installed with npm is a `node` script) need this Node and the
  // account's own program folders on the PATH; hosts often start apps with a bare PATH.
  env.RP_NODE = process.execPath; // Node plugins and tools run with this node
  const home = env.HOME || require('os').homedir();
  if (!env.HOME) env.HOME = home;
  // The account's own home too: some hosts set HOME to the site's folder.
  let account = home;
  try { account = require('os').userInfo().homedir || home; } catch (e) {}
  const extra = [path.dirname(process.execPath)].concat(...[...new Set([home, account])].map((h) => [path.join(h, '.local', 'bin'), path.join(h, '.npm-global', 'bin'), path.join(h, 'bin')]));
  const have = (env.PATH || '').split(path.delimiter).filter(Boolean);
  env.PATH = have.concat(extra.filter((d) => !have.includes(d))).join(path.delimiter);
  log(`starting ${RP} on ${SOCK} (site ${ROOT})`);
  const c = child = spawn(RP, ['serve', '--root', ROOT, '--listen', 'unix:' + SOCK], { env, stdio: ['ignore', 'inherit', 'pipe'] });
  // The program couldn't be started at all (missing, not executable, wrong processor…).
  c.on('error', (e) => {
    if (child !== c) return;
    log(`RustPress could not be started: ${e.message}`);
    child = null;
    if (!stopping) retry('start failed');
  });
  let buf = '';
  c.stderr.on('data', (d) => {
    process.stderr.write(d);
    // The setup key on standard output too: some hosts' logs show only that.
    const key = d.toString().match(/^Not installed yet: .*$/m);
    if (key) console.log(key[0]);
    try { fs.appendFileSync(LOG, d); } catch (e) {}
    if (upstream) return;
    buf = (buf + d.toString()).slice(-4096);
    // Route to the socket only once RustPress itself says it listens there.
    const m = buf.match(/listening on unix:(.+)/);
    if (m && m[1].trim() === SOCK) {
      upstream = { socket: SOCK, secret };
      writeState({ pid: process.pid, socket: SOCK, secret });
      log('RustPress is ready');
    }
  });
  c.on('exit', (code, signal) => {
    if (child !== c) return;
    child = null;
    upstream = null;
    if (!stopping) retry(`RustPress stopped (${signal || code})`);
  });
  setTimeout(() => { restarts = 0; }, 60000).unref();
}
function retry(why) {
  restarts += 1;
  const wait = Math.min(30000, 500 * restarts);
  log(`${why}; starting it again in ${wait} ms`);
  setTimeout(start, wait);
}
// The launcher keeps its state file fresh, so other copies know it's alive.
setInterval(() => { if (mine) { const t = new Date(); try { fs.utimesSync(STATE, t, t); } catch (e) {} } }, 10000).unref();
claim();

const hop = new Set(['connection', 'keep-alive', 'proxy-connection', 'transfer-encoding', 'upgrade', 'te', 'trailer', 'x-rp-proxy']);
function privatePeer(ip) {
  ip = (ip || '').replace(/^::ffff:/, '');
  return ip === '' || ip === '::1' || /^(127\.|10\.|192\.168\.|172\.(1[6-9]|2\d|3[01])\.|fc|fd)/i.test(ip);
}
function forwardHeaders(req, up) {
  const h = {};
  for (const [k, v] of Object.entries(req.headers)) if (!hop.has(k)) h[k] = v;
  const ip = req.socket.remoteAddress || '';
  // Behind the host's own proxy (a local or private peer), its X-Forwarded-For already names the
  // visitor: pass it on as it is. Otherwise the peer is the visitor.
  const trusted = privatePeer(ip);
  if (!(trusted && req.headers['x-forwarded-for'])) h['x-forwarded-for'] = ip || '127.0.0.1';
  // A visitor reaching this file directly can't say what scheme or host they used: only the
  // host's own proxy (a private peer) can.
  if (!trusted) { delete h['x-forwarded-host']; delete h['forwarded']; delete h['x-forwarded-proto']; }
  if (!h['x-forwarded-proto']) h['x-forwarded-proto'] = req.socket.encrypted ? 'https' : 'http';
  h['x-rp-proxy'] = up.secret;
  return h;
}
function unavailable(res) {
  if (!res.headersSent) res.writeHead(503, { 'Content-Type': 'text/plain; charset=utf-8', 'Retry-After': '2' });
  res.end('RustPress is starting. Reload in a moment.');
}

// RustPress takes a moment to start (and hosts start copies of this file on demand): a request
// waits for it rather than getting "starting" straight away.
async function ready(ms) {
  const end = Date.now() + ms;
  for (;;) {
    if (!upstream) claim();
    if (upstream) return upstream;
    if (Date.now() > end) return null;
    await new Promise((r) => setTimeout(r, 150));
  }
}
let lastNote = 0;
function note(msg) {
  if (Date.now() - lastNote > 10000) { lastNote = Date.now(); log(msg); }
}
let failures = 0;
// A direct connection of our own: never a proxy from the environment (Node 24 can route through
// HTTP_PROXY), and connections are reused.
const agent = new http.Agent({ keepAlive: true, maxSockets: 256 });
async function handle(req, res) {
  const target = await ready(20000);
  if (!target) {
    note(`503: RustPress isn't ready (${mine ? 'this copy starts it' : 'waiting for the copy that starts it'})`);
    return unavailable(res);
  }
  const up = http.request({ agent, socketPath: target.socket, method: req.method, path: req.url, headers: forwardHeaders(req, target) }, (r) => {
    failures = 0;
    res.writeHead(r.statusCode || 502, r.headers);
    r.pipe(res);
  });
  up.on('error', (e) => {
    failures += 1;
    note(`503: RustPress at ${target.socket} can't be reached (${e.code || e.message}; socket file ${fs.existsSync(target.socket) ? 'exists' : 'missing'})`);
    if (!mine) {
      upstream = null;
      // The shared one isn't reachable from here (hosts may isolate copies): run our own.
      if (failures >= 3) {
        log('the shared RustPress can\'t be reached from this copy; starting one for it');
        failures = 0;
        mine = true;
        start();
      } else {
        claim();
      }
    }
    unavailable(res);
  });
  // A visitor who goes away frees RustPress's side too.
  res.on('close', () => { if (!res.writableFinished) up.destroy(); });
  req.pipe(up);
}

// Express when the host installed it (hosts detect the app by it); plain Node otherwise.
let server;
try {
  const app = require('express')();
  app.disable('x-powered-by');
  app.use(handle);
  server = http.createServer(app);
} catch (e) {
  server = http.createServer(handle);
}

server.on('upgrade', async (req, socket, head) => {
  const target = await ready(20000);
  if (!target) return socket.destroy();
  const up = net.connect(target.socket, () => {
    const h = forwardHeaders(req, target);
    h.connection = 'Upgrade';
    h.upgrade = req.headers.upgrade || 'websocket';
    let raw = `${req.method} ${req.url} HTTP/1.1\r\n`;
    for (const [k, v] of Object.entries(h)) raw += `${k}: ${Array.isArray(v) ? v.join(', ') : v}\r\n`;
    up.write(raw + '\r\n');
    if (head && head.length) up.write(head);
    socket.pipe(up).pipe(socket);
  });
  const end = () => { socket.destroy(); up.destroy(); };
  up.on('error', end);
  socket.on('error', end);
  socket.on('close', end);
});

const port = process.env.PORT || 3000;
server.listen(port, () => log(`app listening on ${port} (Node ${process.version})`));

function stop() {
  stopping = true;
  if (mine) {
    const st = readState();
    if (st && st.id === ME) { try { fs.unlinkSync(STATE); } catch (e) {} }
  }
  if (child) child.kill('SIGTERM');
  server.close(() => process.exit(0));
  setTimeout(() => process.exit(0), 5000).unref();
}
for (const sig of ['SIGTERM', 'SIGINT']) process.on(sig, stop);
"#;

const PACKAGE_JSON: &str = r#"{
  "name": "rustpress-site",
  "private": true,
  "version": "1.0.0",
  "description": "RustPress, started as a Node.js (Express) app",
  "main": "server.js",
  "scripts": {
    "postinstall": "node rp-install.js",
    "start": "node server.js"
  },
  "dependencies": { "express": "^4.21.2" },
  "engines": { "node": ">=18" }
}
"#;

/// Downloads the RustPress release for this machine at install time and checks it against the
/// release key (the same check as `rp update`).
const INSTALL_JS: &str = r#"// Downloads RustPress for this machine (written by `rp node-setup`). Runs on `npm install`.
'use strict';
const crypto = require('crypto');
const fs = require('fs');
const path = require('path');
const { execFileSync } = require('child_process');

const VERSION = process.env.RP_VERSION || __VERSION__;
const REPO = process.env.RP_REPO || __REPO__;
const KEY = __KEY__; // the RustPress release key (Ed25519)
const dest = path.join(__dirname, 'rp');
// The site folder, as server.js picks it.
const ROOT = process.env.RP_ROOT || __ROOT__ || path.join(require('os').homedir(), 'rustpress-site');

// Until the site is set up, print the setup wizard's key, so it is in the host's deploy log.
function setupKey() {
  const rp = process.env.RP_BIN || dest;
  try {
    try { fs.chmodSync(rp, 0o755); } catch (e) {}
    fs.mkdirSync(ROOT, { recursive: true });
    execFileSync(rp, ['setup-key', '--root', ROOT], { stdio: ['ignore', 'inherit', 'ignore'], timeout: 60000 });
  } catch (e) {
    console.log('RustPress: the setup key is in ' + path.join(ROOT, '.rp-setup-key') + ' once the app starts.');
  }
}

async function get(url) {
  const r = await fetch(url, { redirect: 'follow' });
  if (!r.ok) throw new Error(`${url}: HTTP ${r.status}`);
  return Buffer.from(await r.arrayBuffer());
}

(async () => {
  if (process.env.RP_BIN || fs.existsSync(dest)) return setupKey();
  const arch = { x64: 'x64', arm64: 'arm64' }[process.arch];
  const os = { linux: 'linux', darwin: 'macos' }[process.platform];
  if (!arch || !os) throw new Error(`no RustPress build for ${process.platform}/${process.arch}`);
  const name = `rustpress-${VERSION}-${os}-${arch}.tar.gz`;
  const base = `https://github.com/${REPO}/releases/download/v${VERSION}/`;
  const [sums, sig, tgz] = await Promise.all([get(base + 'SHA256SUMS.txt'), get(base + 'SHA256SUMS.txt.sig'), get(base + name)]);
  const spki = Buffer.concat([Buffer.from('302a300506032b6570032100', 'hex'), Buffer.from(KEY, 'base64')]);
  const key = crypto.createPublicKey({ key: spki, format: 'der', type: 'spki' });
  if (!crypto.verify(null, sums, key, sig)) throw new Error('SHA256SUMS.txt is not signed by the RustPress release key');
  const want = sums.toString().split('\n').map((l) => l.trim().split(/\s+/)).find((p) => p[1] === name);
  const got = crypto.createHash('sha256').update(tgz).digest('hex');
  if (!want || want[0] !== got) throw new Error(`${name}: checksum mismatch`);
  const tmp = fs.mkdtempSync(path.join(__dirname, '.rp-'));
  fs.writeFileSync(path.join(tmp, name), tgz);
  execFileSync('tar', ['xzf', name], { cwd: tmp });
  fs.copyFileSync(path.join(tmp, name.replace('.tar.gz', ''), 'rp'), dest);
  fs.chmodSync(dest, 0o755);
  fs.rmSync(tmp, { recursive: true, force: true });
  console.log(`RustPress ${VERSION} installed (${os}-${arch}, signature checked).`);
  setupKey();
})().catch((e) => {
  console.error('RustPress download failed: ' + e.message);
  process.exit(1);
});
"#;

/// Write server.js and package.json into `dir`, pointing at this program and this site.
pub fn setup(app: &crate::app::App, dir: &std::path::Path) -> Result<Vec<String>, String> {
    let exe = crate::config::real_path(crate::update::current_exe()).map_err(|e| e.to_string())?;
    let root = crate::config::real_path(&app.cfg.root).map_err(|e| e.to_string())?;
    write(dir, Some(&exe), Some(&root))
}

/// The downloadable app (`rp node-setup --portable`, built for each release): no paths of this
/// machine. It runs the `rp` next to server.js and keeps the site in ~/rustpress-site (or RP_ROOT).
pub fn portable(dir: &std::path::Path) -> Result<Vec<String>, String> {
    write(dir, None, None)
}

fn write(dir: &std::path::Path, exe: Option<&std::path::Path>, root: Option<&std::path::Path>) -> Result<Vec<String>, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let js = |p: Option<&std::path::Path>| p.map_or("null".to_string(), |p| serde_json::to_string(&p.display().to_string()).unwrap_or_default());
    let q = |s: &str| serde_json::to_string(s).unwrap_or_default();
    let server = SERVER_JS.replace("__RP__", &js(exe)).replace("__ROOT__", &js(root));
    let install =
        INSTALL_JS.replace("__ROOT__", &js(root)).replace("__VERSION__", &q(crate::app::VERSION)).replace("__REPO__", &q(&crate::update::repo())).replace("__KEY__", &q(crate::update::SIGNING_KEY));
    let mut done = Vec::new();
    for (name, text) in [("server.js", server.as_str()), ("rp-install.js", install.as_str()), ("package.json", PACKAGE_JSON)] {
        let p = dir.join(name);
        if name == "package.json" && p.exists() {
            done.push(format!("kept the existing {}", p.display()));
            continue;
        }
        std::fs::write(&p, text).map_err(|e| format!("{}: {e}", p.display()))?;
        done.push(format!("wrote {}", p.display()));
    }
    Ok(done)
}
