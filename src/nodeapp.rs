//! `rp node-setup`: run RustPress as a host's "Node.js app" (Hostinger Business/Cloud, cPanel's
//! Node.js apps, Plesk…). The host starts `server.js` and sends the site's traffic to `$PORT`;
//! server.js starts `rp serve` on a private port, restarts it if it stops, and passes requests and
//! WebSockets through. Everything works as on a server (agents, realtime, plugins kept running).

const SERVER_JS: &str = r#"// RustPress as a Node.js app (written by `rp node-setup`). The host runs this file; it starts
// RustPress on a private port and passes the site's requests (and WebSockets) to it.
'use strict';
const { spawn } = require('child_process');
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
fs.mkdirSync(ROOT, { recursive: true });
const INNER = Number(process.env.RP_INNER_PORT) || 20000 + (process.pid % 20000);

let child = null;
let stopping = false;
let restarts = 0;
function start() {
  const env = Object.assign({}, process.env);
  delete env.PORT; // RustPress listens on the private port, not the host's
  child = spawn(RP, ['serve', '--root', ROOT, '--listen', '127.0.0.1:' + INNER], { env, stdio: 'inherit' });
  child.on('exit', (code, signal) => {
    child = null;
    if (stopping) return;
    restarts += 1;
    const wait = Math.min(30000, 500 * restarts);
    console.error(`RustPress stopped (${signal || code}); starting it again in ${wait} ms`);
    setTimeout(start, wait);
  });
  setTimeout(() => { restarts = 0; }, 60000).unref();
}
start();

const hop = new Set(['connection', 'keep-alive', 'proxy-connection', 'transfer-encoding', 'upgrade', 'te', 'trailer']);
function forwardHeaders(req) {
  const h = {};
  for (const [k, v] of Object.entries(req.headers)) if (!hop.has(k)) h[k] = v;
  const ip = req.socket.remoteAddress || '';
  h['x-forwarded-for'] = req.headers['x-forwarded-for'] ? req.headers['x-forwarded-for'] + ', ' + ip : ip;
  if (!h['x-forwarded-proto']) h['x-forwarded-proto'] = req.socket.encrypted ? 'https' : 'http';
  return h;
}

function handle(req, res) {
  const up = http.request({ host: '127.0.0.1', port: INNER, method: req.method, path: req.url, headers: forwardHeaders(req) }, (r) => {
    res.writeHead(r.statusCode || 502, r.headers);
    r.pipe(res);
  });
  up.on('error', () => {
    if (!res.headersSent) res.writeHead(503, { 'Content-Type': 'text/plain; charset=utf-8', 'Retry-After': '2' });
    res.end('RustPress is starting. Reload in a moment.');
  });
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

server.on('upgrade', (req, socket, head) => {
  const up = net.connect(INNER, '127.0.0.1', () => {
    const h = forwardHeaders(req);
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
});

const port = process.env.PORT || 3000;
server.listen(port, () => console.log(`RustPress app: listening on ${port}, RustPress on 127.0.0.1:${INNER}`));

for (const sig of ['SIGTERM', 'SIGINT']) {
  process.on(sig, () => {
    stopping = true;
    if (child) child.kill('SIGTERM');
    server.close(() => process.exit(0));
    setTimeout(() => process.exit(0), 5000).unref();
  });
}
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

async function get(url) {
  const r = await fetch(url, { redirect: 'follow' });
  if (!r.ok) throw new Error(`${url}: HTTP ${r.status}`);
  return Buffer.from(await r.arrayBuffer());
}

(async () => {
  if (process.env.RP_BIN || fs.existsSync(dest)) return;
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
})().catch((e) => {
  console.error('RustPress download failed: ' + e.message);
  process.exit(1);
});
"#;

/// Write server.js and package.json into `dir` (the host's app folder).
pub fn setup(app: &crate::app::App, dir: &std::path::Path) -> Result<Vec<String>, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let exe = std::fs::canonicalize(crate::update::current_exe()).map_err(|e| e.to_string())?;
    let root = std::fs::canonicalize(&app.cfg.root).map_err(|e| e.to_string())?;
    let js = |p: &std::path::Path| serde_json::to_string(&p.display().to_string()).unwrap_or_default();
    let q = |s: &str| serde_json::to_string(s).unwrap_or_default();
    let server = SERVER_JS.replace("__RP__", &js(&exe)).replace("__ROOT__", &js(&root));
    let install = INSTALL_JS.replace("__VERSION__", &q(crate::app::VERSION)).replace("__REPO__", &q(&crate::update::repo())).replace("__KEY__", &q(crate::update::SIGNING_KEY));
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
