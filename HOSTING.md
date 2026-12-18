# Setting up and hosting RustPress

RustPress is one program, `rp` (`rp.exe` on Windows). It contains the web server, the admin,
the default theme and the plugin SDKs. You don't need Rust, PHP, a web server or a database
server to run a site: SQLite is built in.

## Where can I host it?

| where | works? | how |
|-------|--------|-----|
| Your own server or a VPS (Hostinger VPS, DigitalOcean Droplet, Hetzner, AWS EC2, Lightsail…) | **Yes, everything** | [Host it on a server](#4-host-it-on-a-server) |
| Docker anywhere | **Yes, everything** | [Docker](#5-docker-and-container-platforms) |
| Render, Railway, Fly.io (with a disk/volume) | **Yes, everything** | [Container platforms](#container-platforms) |
| DigitalOcean App Platform, or any platform without a disk | **Yes, with limits** (outside database and media storage; install themes and plugins in the image) | [Container platforms](#container-platforms) |
| Shared hosting (Hostinger, cPanel, Plesk, DirectAdmin…) | **Yes, with limits** (FastCGI is fast; plain CGI works with fewer features) | [Shared hosting](#6-shared-hosting-cgi-and-fastcgi) |
| AWS Lambda, Google Cloud Run | **Partly** (untested; no background work between requests) | [Serverless](#serverless-aws-lambda-cloud-run) |
| Cloudflare Workers, Vercel/Netlify functions | **No** (not for the site itself) | [Cloudflare](#cloudflare) |
| Static hosts (GitHub Pages, GitLab Pages, Netlify, Cloudflare Pages) | **The public site only**, as a static copy; RustPress runs elsewhere (even your computer) | [Static publishing](#static-publishing) |

1. [Download](#1-download)
2. [Try it on your computer](#2-try-it-on-your-computer)
3. [The setup wizard](#3-the-setup-wizard)
4. [Host it on a server](#4-host-it-on-a-server) (Linux with systemd, HTTPS with Caddy or nginx)
5. [Docker and container platforms](#5-docker-and-container-platforms): Render, Railway, Fly.io, DigitalOcean, Cloudflare, static publishing, AWS
6. [Shared hosting](#6-shared-hosting-cgi-and-fastcgi) (Hostinger, cPanel…): FastCGI and CGI, cron jobs, what works and what doesn't
7. [Windows, macOS and Android](#7-windows-macos-and-android)
8. [After setup](#8-after-setup): moving from WordPress, email, site address, AI agents, logs, optional programs
9. [Updates](#9-updates): from the admin or `rp update`, without downtime
10. [Backups](#10-backups)
11. [Several sites on one server](#11-several-sites-on-one-server)
12. [Security checklist](#12-security-checklist)
13. [Reference](#13-reference): settings, environment variables, commands, signals
14. [Troubleshooting](#14-troubleshooting)

## 1. Download

**Linux or macOS, one command** (a server over SSH, or your computer):

```sh
curl -fsSL https://raw.githubusercontent.com/Witsberry/RustPress/main/install.sh | sh
```

It picks the right build, checks it against the release checksums and the RustPress release
signature (with openssl), and installs `rp` into `/usr/local/bin` (with sudo when this user may use it), or into
`~/.local/bin` otherwise: hosting-panel accounts (CyberPanel, CloudPanel, cPanel…) usually have
sudo but may not use it, and get a per-user install plus the line that adds it to the PATH. Options: `RP_VERSION=0.1.1` for a given version,
`RP_INSTALL_DIR=/opt/rustpress/bin` for another folder. Prefer to read it first? Download
[`install.sh`](install.sh), look, then run `sh install.sh`. On shared hosting without root it
installs into `~/.local/bin`; use that path in `rp cgi-setup`.

**Or by hand**: get the file for your system from the [Releases page](https://github.com/Witsberry/RustPress/releases):

| system | file |
|--------|------|
| Linux, Intel/AMD (any distribution, including Alpine and older ones) | `rustpress-…-linux-x64.tar.gz` |
| Linux, ARM (Raspberry Pi 4/5, AWS Graviton, Ampere) | `rustpress-…-linux-arm64.tar.gz` |
| Android phones and tablets (Termux) | `rustpress-…-android-arm64.tar.gz` |
| macOS, Apple Silicon (M1 and later) | `rustpress-…-macos-arm64.tar.gz` |
| macOS, Intel | `rustpress-…-macos-x64.tar.gz` |
| Windows 10/11, Windows Server | `rustpress-…-windows-x64.zip` |

The Linux builds are fully static: they need no system libraries and run on any distribution.

Optional: check the download against `SHA256SUMS.txt` from the same release:

```sh
sha256sum -c SHA256SUMS.txt --ignore-missing      # Linux
shasum -a 256 -c SHA256SUMS.txt --ignore-missing  # macOS
```

Unpack it:

```sh
tar xzf rustpress-*-linux-x64.tar.gz
cd rustpress-*-linux-x64
```

On Windows, right-click the zip and choose *Extract All*.

**macOS only:** the program isn't signed by Apple yet, so macOS blocks it the first time. Allow it
once with `xattr -d com.apple.quarantine ./rp`, or open *System Settings › Privacy & Security*
and click *Open Anyway*.

## 2. Try it on your computer

```sh
./rp serve --root mysite
```

On Windows (PowerShell or Command Prompt):

```bat
rp.exe serve --root mysite
```

`mysite` is the site folder. It's created if needed and holds everything: settings
(`rp-config.toml`), the database, uploads, themes and plugins. Then open the address it prints,
<http://127.0.0.1:8080/rp-admin/install?key=…>. The **setup key** in that address makes sure
only you can set the site up (until it is installed, anyone who can reach the server could
otherwise do it); it is also in the file `.rp-setup-key` in the site folder, and goes away once
the site is installed.

If port 8080 is taken, RustPress uses the next free one and prints the address. Choose one
yourself with `--listen 127.0.0.1:9000`. Stop the server with Ctrl+C.

## 3. The setup wizard

**Step 1: Database.**

* **SQLite (recommended):** nothing to set up. The database is one file,
  `rp-content/database.sqlite`, and it's easy to back up. It's right for most sites, including
  busy ones.
* **MySQL / MariaDB:** use this when your host provides MySQL, or to run on an **existing
  WordPress database** (enter its name, user, password, host and table prefix, usually `wp_`).
  RustPress uses WordPress's own tables, so the content, users and passwords carry over. Under
  *Moving a WordPress site?* enter its `wp-content` folder (opened and filled in for you when a
  `wp-content` folder is in the site folder); see
  [Moving from WordPress (the whole site)](#moving-from-wordpress-the-whole-site).
* **PostgreSQL:** for a PostgreSQL server.

For MySQL, MariaDB and PostgreSQL the database must already exist (create it in your host's
control panel, or with `CREATE DATABASE rustpress;`). RustPress tests the connection, saves the
details in `rp-config.toml` and restarts itself on the new database.

**Step 2: Site.** Site title, your administrator username, password and email. The site address
is taken from the browser address you used, so run the wizard through the real domain once the
site is public, or change it afterwards (see [Site address](#site-address)).

You can also install from the command line instead of the browser:

```sh
./rp install --root mysite --url https://example.com --title "My Site" \
    --user admin --password - --email you@example.com
```

`--password -` reads the password from what you type (or pipe in), so other accounts on the server can't see it in the process list. `RP_ADMIN_PASSWORD` in the environment works too.

## 4. Host it on a server

A small VPS is enough (1 CPU and 512 MB of memory run a typical site comfortably). The steps
below are for Linux with systemd (Ubuntu, Debian, Fedora, Rocky and similar). RustPress listens
on the server itself, and a reverse proxy in front of it serves the public domain over HTTPS.

### Install the program and a site folder

```sh
sudo useradd --system --home /srv/mysite --create-home rustpress
sudo install -d -o rustpress -g rustpress /opt/rustpress
sudo install -m 755 -o rustpress -g rustpress rp /opt/rustpress/rp
sudo ln -s /opt/rustpress/rp /usr/local/bin/rp      # so `rp` works in the shell
```

The program lives in a folder owned by the `rustpress` user, so **Dashboard › Updates** can update
it from the admin. If you'd rather keep it root-owned (for example `/usr/local/bin/rp`), updates
still work, but only from the shell with `sudo rp update`.

### Run it as a service

Create `/etc/systemd/system/rustpress.service`:

```ini
[Unit]
Description=RustPress
After=network-online.target
Wants=network-online.target

[Service]
User=rustpress
WorkingDirectory=/srv/mysite
ExecStart=/opt/rustpress/rp serve --root /srv/mysite --listen 127.0.0.1:8080
# `systemctl reload rustpress` restarts without dropping a request (also picks up rp-config.toml).
ExecReload=/bin/kill -USR2 $MAINPID
Restart=on-failure
# Lets RustPress give each plugin program hard CPU, memory and process limits (cgroups).
Delegate=yes
# Optional: point at MySQL/PostgreSQL here instead of in rp-config.toml. The address holds the
# database password, so it goes in a file only root can read (not in this unit, which anyone
# on the server can read with `systemctl show`): /etc/rustpress/env, owner root, mode 0600,
# with the line RP_DATABASE_URL=mysql://user:password@127.0.0.1:3306/rustpress
# EnvironmentFile=/etc/rustpress/env

[Install]
WantedBy=multi-user.target
```

```sh
# Only with EnvironmentFile=: the database address, readable by root only.
sudo install -d -m 0700 /etc/rustpress && sudo install -m 0600 /dev/null /etc/rustpress/env && sudoedit /etc/rustpress/env
sudo systemctl daemon-reload
sudo systemctl enable --now rustpress
sudo systemctl status rustpress        # should say "active (running)"
journalctl -u rustpress -f             # the log
sudo systemctl reload rustpress        # restart without downtime, e.g. after editing rp-config.toml
```

Scheduled posts, email, cron events and plugins' background jobs (with retries) run inside the
server; you don't need a cron job. See README › "Scheduled tasks and background jobs".

### A hardened service (optional)

The same service with systemd's own protections: the program can write only the site folder and
its own folder, sees no other home folders, and can't gain privileges. Use it instead of the unit
above when the paths match yours (`/srv/mysite`, `/opt/rustpress`).

```ini
[Unit]
Description=RustPress (hardened)
After=network-online.target
Wants=network-online.target

[Service]
User=rustpress
WorkingDirectory=/srv/mysite
ExecStart=/opt/rustpress/rp serve --root /srv/mysite --listen 127.0.0.1:8080
ExecReload=/bin/kill -USR2 $MAINPID
Restart=on-failure
Delegate=yes
# MySQL/PostgreSQL address with its password: in a root-only file (0600), never Environment=.
# EnvironmentFile=/etc/rustpress/env

# The whole system read-only, except these two folders.
ProtectSystem=strict
# The site: database, uploads, plugins, themes, logs, cache.
ReadWritePaths=/srv/mysite
# The program's folder: `rp update` puts the new program and rp.previous here.
ReadWritePaths=/opt/rustpress
PrivateTmp=yes
# A site under /home: use `ProtectHome=tmpfs` and `BindPaths=/home/you/mysite` instead.
ProtectHome=yes
NoNewPrivileges=yes
ProtectKernelModules=yes
LockPersonality=yes
SystemCallArchitectures=native
# AF_NETLINK: bubblewrap sets up the sandbox's own network with it.
RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6 AF_NETLINK
# No capabilities: a port under 1024 needs CAP_NET_BIND_SERVICE here and in AmbientCapabilities=.
CapabilityBoundingSet=

[Install]
WantedBy=multi-user.target
```

What breaks if you change it:

- **Self-update**: without `ReadWritePaths=` for the program's folder, `rp update` and
  Dashboard › Updates fail with "read-only file system" (`sudo rp update` from the shell still works).
- **Plugin, Tailwind and agent sandboxes**: bubblewrap (the Tailwind CLI, building Rust plugins,
  Antigravity CLI chats) needs unprivileged user namespaces and an untouched `/proc`. Don't add `RestrictNamespaces=`,
  `PrivateUsers=`, `ProtectKernelTunables=` or `ProtectKernelLogs=` (the last two cover parts
  of `/proc`, and bubblewrap then can't mount its own: Tailwind runs with only RustPress's
  check, and plugin builds and Antigravity CLI chats are refused), and don't remove `AF_NETLINK`. Plugin
  programs themselves are sandboxed with Landlock and seccomp, which none of these affect.
- **Uploads**: the media library, plugin and theme installs, backups and the database all live
  in the site folder; without `ReadWritePaths=/srv/mysite` every save fails.
- **cgroup limits**: `Delegate=yes` gives each plugin program hard CPU, memory and process
  limits. `ProtectControlGroups=yes` makes `/sys/fs/cgroup` read-only and turns them off (Site
  Health says so); on systemd 257 or later, `ProtectControlGroups=private` keeps them.

Check the file with `sudo systemd-analyze verify /etc/systemd/system/rustpress.service`, and see
what is still open with `systemd-analyze security rustpress`.

### HTTPS with Caddy (easiest)

[Caddy](https://caddyserver.com/docs/install) gets and renews certificates by itself. Point your
domain's DNS (A/AAAA records) at the server, then put this in `/etc/caddy/Caddyfile`:

```
example.com {
    reverse_proxy 127.0.0.1:8080
}
```

```sh
sudo systemctl reload caddy
```

### HTTPS with nginx

```nginx
server {
    listen 80;
    server_name example.com;
    client_max_body_size 256m;               # largest upload

    location / {
        proxy_pass http://127.0.0.1:8080;
        proxy_set_header Host $host;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_read_timeout 300s;             # AI agents and big imports can take a while
    }

    # Realtime (live admin notifications, and your own apps under Settings › Realtime)
    location /rp-ws/ {
        proxy_pass http://127.0.0.1:8080;
        proxy_http_version 1.1;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection "upgrade";
        proxy_set_header Host $host;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_read_timeout 3600s;
    }
}
```

Caddy passes WebSockets through without extra settings.

Then add a certificate with `sudo certbot --nginx -d example.com`.

Run the setup wizard at `https://example.com/rp-admin/install`. RustPress takes visitors'
real addresses from the proxy's `X-Forwarded-For` header, but only when the proxy runs on the same
machine.

### Realtime (WebSockets)

`rp serve` includes a WebSocket server at `/rp-ws` that speaks the Pusher Channels protocol. The
admin uses it for live notifications, badges and chat updates. You can use it for your own apps
too: create one under **Settings › Realtime** and connect with `pusher-js` (`wsPath: '/rp-ws'`)
or Laravel Echo; publish from your server with any Pusher library (host, port and `path: '/rp-ws'`),
from plugins with `realtime_publish`, or over HTTP at `POST /rp-ws/apps/<id>/events`, signed the
Pusher way.
- Behind nginx, add the `location /rp-ws/` block above. Caddy needs nothing extra.
- Connections live in the `rp serve` process. After an update or restart, clients reconnect by
  themselves.
- Under CGI or FastCGI (shared hosting) there is no WebSocket. The admin polls instead.

### Firewall

Only the proxy needs to be reachable from outside:

```sh
sudo ufw allow OpenSSH && sudo ufw allow 80,443/tcp && sudo ufw enable
```

Keep `--listen 127.0.0.1:…` so RustPress itself isn't exposed directly.

## 5. Docker and container platforms

The repository has a `Dockerfile`: it builds RustPress from source and makes a small image that
runs `rp serve`. Everything the site keeps (settings, the SQLite database, uploads, themes,
plugins, logs) is in **`/data`**, so give that folder a persistent volume.

```sh
docker build -t rustpress .
docker run -d --name mysite -p 127.0.0.1:8080:8080 -v mysite:/data \
  -e RP_SECRET_KEY=$(openssl rand -hex 32) --restart unless-stopped rustpress
```

Put Caddy or nginx in front for HTTPS as above. Updating: `docker exec mysite rp update` switches the
running container over without downtime, but a recreated container starts from its image again;
rebuild the image to keep an update (the site in the volume is kept).

### Container platforms

Render, Railway, Fly.io and DigitalOcean build the `Dockerfile` from your copy of this repository
and give you HTTPS. RustPress reads its settings from the environment there:

| variable | what it does |
|----------|--------------|
| `PORT` | set by the platform; RustPress listens on `0.0.0.0:$PORT` |
| `RP_SECRET_KEY` | **set it** (64 random characters, e.g. `openssl rand -hex 32`): keeps people logged in across deploys |
| `RP_DATABASE_URL` | an outside database (see below); without it, SQLite in `/data` |
| `RP_TRUSTED_PROXIES` | `private` (already set in the image): visitors' real addresses come from the platform's load balancer |
| `RP_CACHE_URL` | optional Redis/Valkey (Render Key Value, Railway Redis, Upstash…) |

| platform | ready-made config | persistent disk | steps |
|----------|------------------|-----------------|-------|
| **Render** | `deploy/render/render.yaml` | yes (paid plans) | New › Blueprint › this repository. The blueprint adds a 5 GB disk at `/data` and generates `RP_SECRET_KEY`. |
| **Railway** | `deploy/railway/railway.json` | yes (volumes) | New project › Deploy from GitHub; add a **Volume** mounted at `/data`; add `RP_SECRET_KEY`. |
| **Fly.io** | `deploy/fly/fly.toml` | yes (volumes) | `fly volumes create rustpress_data --size 3`, `fly secrets set RP_SECRET_KEY=$(openssl rand -hex 32)`, `fly deploy --config deploy/fly/fly.toml`. |
| **DigitalOcean App Platform** | `deploy/digitalocean/app.yaml` | **no** | needs an outside database and media storage; see below. |

**First visit:** the setup wizard asks for a one-time **setup key**, printed in the platform's
logs at start (`Not installed yet: open …/rp-admin/install?key=…`), so nobody else can claim a
new site before you do.

Run **one instance** with a disk (SQLite and uploads live on it). For several instances, use an
outside database, Redis/Valkey (`RP_CACHE_URL`) and S3/R2 media storage, and install themes and
plugins in the image.

**Outside databases** (Render/Railway/DigitalOcean/Neon/Supabase PostgreSQL, PlanetScale/Aiven
MySQL…): paste the URL they give you into `RP_DATABASE_URL`. TLS works the way the providers
expect: `?sslmode=require` encrypts (most providers' default), `?sslmode=verify-full` also checks
the certificate (public roots, or `&sslrootcert=/path/ca.pem`). MySQL accepts the same, or
`?ssl-mode=REQUIRED`.

**Platforms without a disk** (DigitalOcean App Platform, Cloud Run, any setup with
`auto_stop`/scale-to-zero and no volume): the container's files are thrown away on every deploy or
restart. That means:

* the database must be outside (`RP_DATABASE_URL`);
* uploads must go to S3, R2 or Spaces with a media storage plugin (see the plugin protocol);
* themes and plugins installed from the admin disappear on the next deploy: add them to the image
  instead (copy them into `/data/rp-content/themes` and `plugins` in your Dockerfile), or build and
  export them on your computer and include them;
* the daily log files and AI chats start empty after a restart.

### Serverless (AWS Lambda, Cloud Run)

Not tested. RustPress is a normal web server, so a container platform that keeps it running
(App Runner, ECS/Fargate, Cloud Run with minimum instances 1 and an outside database and storage)
works like the platforms above. Functions that start per request (AWS Lambda with the Lambda Web
Adapter) can serve pages, but anything in the background (scheduled tasks, AI agents, email
retries) only runs while a request does: schedule `/rp-cron` with EventBridge, and keep AI work
on another host.

### Cloudflare

Cloudflare Workers can't run RustPress itself: Workers are small JavaScript/WebAssembly functions
with no files, no background work and strict size and time limits, and RustPress is a full server
with a database, uploads and plugins. What works well:

* **Cloudflare in front of RustPress** (wherever it runs): DNS, HTTPS, caching of public pages
  at the edge, protection from attacks. **Settings › Speed** sets it up: how long Cloudflare may
  keep pages, a zone ID and API token so every change purges Cloudflare's cache, and the Cache
  Rule to paste into Cloudflare. Without that rule Cloudflare passes every page through to your
  server (`cf-cache-status: DYNAMIC`), so a visitor far from it waits for the round trip on every
  page. Set `trusted_proxies` to Cloudflare's ranges (or `private` behind a tunnel) so visitors'
  addresses are right.
* **Static publishing** to Cloudflare Pages (see [Static publishing](#static-publishing)).
* **Cloudflare R2** for media (S3-compatible media storage plugin).
* **Headless**: RustPress keeps the admin and the API on a server; the public site is a front
  end on Cloudflare Pages/Workers (see [Headless](#headless-another-front-end)).

### Static publishing

Keep RustPress where you write (your computer, a small server) and serve visitors a static copy
from GitHub Pages, GitLab Pages, Codeberg Pages, Netlify or Cloudflare Pages. **Tools › Static
publishing**: the repository's https address, a branch (`gh-pages`), an access token that can
write to it (GitHub: fine-grained, this repository only, Contents read and write), its user name
(GitHub: leave `x-access-token`; GitLab: `oauth2`; Codeberg: yours), and the public address the
copy is served at (`https://you.github.io/site` or your domain). Needs pretty permalinks.
**Publish now**, or let every change publish a minute later. `rp publish` does the same from the
command line (`--dry-run` shows what would go out). Another static host: `rp export DIR --base
URL` writes the same files to a folder.

#### Step by step: GitHub Pages

1. **Make the repository.** On GitHub, **+ › New repository** (github.com/new). Any name
   (`site`); **Public** (GitHub Pages serves private repositories only on paid plans); leave it
   empty (no README needed). Copy its address from **Code › HTTPS**:
   `https://github.com/you/site.git`.
2. **Make the token.** Profile picture › **Settings › Developer settings › Personal access
   tokens › Fine-grained tokens › Generate new token** (github.com/settings/personal-access-tokens/new).
   * Name: `RustPress publish`. Expiration: up to a year (note the date).
   * **Repository access: Only select repositories**, and pick this repository.
   * **Permissions › Repositories › Add permissions › Contents**, then set it to **Read and
     write**. (Metadata, read-only, comes with it.) Without Contents the publish stops with "it
     can't write to this repository".
   * **Generate token** and copy it now: GitHub shows it once.
3. **In RustPress**, Tools › Static publishing: the repository address, branch `gh-pages`, user
   name `x-access-token`, the token, and the public address: `https://you.github.io/site` (a
   repository named `you.github.io`: `https://you.github.io`). **Save Changes**, then **Publish now**.
   Reload: Recent publishes says "Published commit …".
4. **Turn on Pages** (once, after the first publish made the branch). The repository's
   **Settings › Pages › Build and deployment**: Source **Deploy from a branch**, branch
   **gh-pages**, folder **/ (root)**, **Save**. A minute later the site is at the public address.
5. **Your own domain** (optional): put it in Public address (RustPress adds the `CNAME` file),
   set it in Settings › Pages › Custom domain, and point the domain's DNS at GitHub as that page
   says.

When the token expires, publishing stops with "check it is right and hasn't expired": make a new
one the same way and paste it in (leave the field empty to keep the saved one).

**Other hosts**, the same way:

* **GitLab Pages:** a blank project; token: avatar › **Edit profile › Access tokens › Add new
  token**, scope `write_repository`; user name `oauth2`; any branch (`pages`). RustPress adds
  the `.gitlab-ci.yml` GitLab needs to serve it (hosts named `gitlab…`). Site at
  `https://you.gitlab.io/project` (Deploy › Pages shows it).
* **Codeberg Pages:** a repository; token: **Settings › Applications › Access tokens**,
  repository: read and write; user name: yours; branch `pages`. Site at
  `https://you.codeberg.page/repository`.
* **Cloudflare Pages:** they deploy from a Git repository, so publish to GitHub as above (steps
  1 to 3; the repository may stay private; GitHub Pages left off). Then in Cloudflare: **Workers &
  Pages › Create › Pages › Connect to Git**, let it see that repository, and set production branch
  `gh-pages`, framework preset None, build command empty, build output directory `/`. **Save and
  Deploy**: the site is at `https://<project>.pages.dev`. Put that (or your domain, added under the
  project's Custom domains) in Public address and publish again. From then on every publish
  deploys by itself in about a minute; `_redirects`, `_headers` and `404.html` are used.
  Without GitHub: `rp export DIR --base https://<project>.pages.dev`, then
  `npx wrangler pages deploy DIR --project-name <project>` each time.
* **Netlify:** the same way: publish to GitHub, then **Add new site › Import an existing
  project**, pick the repository, branch `gh-pages`, build command empty, publish directory `/`.

#### What a publish does

* Each publish replaces the branch's files with the site as visitors see it: no drafts, private or
  password-protected posts, and only the files the pages use. Only changed files are sent.
* The host: GitHub Pages: Settings › Pages › Deploy from a branch › `gh-pages` / root. Netlify and
  Cloudflare Pages: connect the repository, no build command, output folder `/`. Redirects go out
  as `_redirects` (Netlify, Cloudflare) and as forwarding pages (GitHub).
* Anything that needs the server doesn't work on the copy: comments, search, sign-in, forms,
  carts, realtime. The screen lists what applies to your site.
* Plain CGI: a big site may take longer than the host lets a request run; run `rp publish` from
  cron or SSH there.

## 6. Shared hosting (CGI and FastCGI)

Shared hosting (Hostinger's shared plans, cPanel, Plesk, DirectAdmin…) runs your files through a
web server you can't configure, usually Apache or LiteSpeed, and doesn't let your own programs
keep running. RustPress runs there as `rp cgi`, started by the web server:

* **FastCGI** (Apache's mod_fcgid, LiteSpeed, also nginx/Caddy): the web server keeps RustPress
  running and sends it requests; one process answers many at once. As fast as `rp serve`
  (measured: about 80,000 cached pages a second behind nginx, about 1 ms per page through
  Apache). Most shared hosts have it.
* **CGI** (any host with cgi-bin): a new RustPress for every request. Still quick: about 6 ms for
  a cached page, 12 ms for a new one; a page that calls a PHP plugin adds about 25 ms per call.

`rp cgi` picks the right one by itself, and `rp cgi-setup` writes what's needed.

### As a Node.js app (preferred where the host offers Node.js apps)

Hosts with Node.js apps (Hostinger Business and Cloud, cPanel's "Setup Node.js App", Plesk) keep an
app running for you. RustPress then runs as on a server: full speed, AI agents, realtime, plugins
kept running.

**Easiest: download and upload.** Each release has a ready Node.js app:
`rustpress-<version>-node-linux-x64.zip` (ARM servers: `-node-linux-arm64.zip`). It holds
`server.js`, `package.json` and the RustPress program, so there's nothing to build and nothing to
download on the host.

1. Download the zip from the [releases page](https://github.com/Witsberry/RustPress/releases).
2. Deploy it as a Node.js app (Hostinger: Websites › Add website › Node.js app › upload the zip;
   framework Express, entry `server.js`). The site (settings, database, uploads) is kept in
   `~/rustpress-site`, outside the app folder, so uploading a newer zip keeps it. Set the app's
   environment variable `RP_ROOT` to keep it somewhere else.
3. Open the site: the setup wizard starts. Its **setup key** is in the deploy log (`RustPress setup
   key: …`), the app's log, and `~/rustpress-site/.rp-setup-key`; `rp setup-key` prints it too.

Or make the app folder yourself (on your computer or over SSH):
```sh
rp node-setup --dir rustpress-app --root ~/rustpress-site
```
That writes `package.json` (an Express app), `server.js` and `rp-install.js`, pointing at this
program and this site. Deployed without `rp` inside, `npm install` downloads RustPress for the
server and checks it against the release key. `rp node-setup --portable --dir DIR` writes the
same files as the release zip, with no paths of this machine.

`server.js` starts `rp serve` on a private Unix socket (no port, so it works on hosts that refuse
local TCP between processes), passes requests and WebSockets to it, and starts it
again if it stops. On hosts that cap processes, RustPress starts fewer threads by itself (`threads`
in `rp-config.toml` or `RP_THREADS` sets them).

- **The socket is private.** It is `.rp.sock` in the site folder (or in the home folder when that
  path is too long), mode 600, and RustPress answers only requests carrying a secret that server.js
  makes for each start; anything else gets 403 and can't fake visitor addresses.
- **What the host allows:** Tools › Site Health › *This host* (or `rp doctor` over SSH) measures
  the account's thread and memory limits, whether programs can reach each other over local TCP,
  which of Node.js, PHP and Python are installed, disk space and outgoing HTTPS. Known limits of
  Node.js hosting:
  - Some hosts (Hostinger) refuse local TCP even inside one program. RustPress then talks to
    plugin programs over their stdin/stdout instead: PHP plugins run in a kept-running worker
    that forks a fresh copy per call (needs PHP's `pcntl`; per call otherwise), and Node.js
    services written with the SDK (`wp.run()`) answer over their pipes. Python plugins and other
    services need local TCP for their calls back to RustPress; prefer `js` or WebAssembly there.
  - Hosts may stop the app when nobody visits; scheduled posts and emails then run on the next
    visit. For exact times, add a cron job in the panel: `curl -s https://YOUR-SITE/rp-cron`
    every 5 minutes.
  - Thread and memory caps are low: RustPress sizes its threads and plugin compiling to fit.
- **One RustPress per site.** When the host runs several copies of server.js, the first one starts
  RustPress and the others pass traffic to it. The site folder's `.rp-launcher.json` (mode 600)
  records where it listens. If that copy is stopped or killed, RustPress stops with it, and another
  copy takes over within a second or two.

### Steps (CGI and FastCGI)

1. **Check you have SSH** (hPanel › Advanced › SSH Access on Hostinger; "Terminal" in cPanel).
   Without SSH you can still upload the files with the file manager, but these steps are easiest
   with it.
2. **Upload `rp`** (the Linux x86_64 build, `rp-linux-x86_64`; ARM servers: `rp-linux-aarch64`) to
   your home folder, **not** into `public_html`, and make it runnable:
   ```sh
   mkdir -p ~/rustpress && mv rp-linux-x86_64 ~/rustpress/rp && chmod +x ~/rustpress/rp
   ```
3. **Make the site folder next to `public_html`** (never inside it: it holds your settings and
   database) and write the web files:
   ```sh
   mkdir -p ~/rustpress/site
   ~/rustpress/rp cgi-setup --public ~/public_html --root ~/rustpress/site
   ```
   This writes `rp.fcgi` and `rp.cgi` (two tiny start scripts), an `.htaccess` that sends every
   address to RustPress (FastCGI when the server has it, else CGI) and links the uploads folder so
   images are served straight from disk. An existing `.htaccess` isn't overwritten: the new one is
   written as `.htaccess.rustpress` (add `--force` to replace it; the old one is kept).
   **Your site shows the start script's text** (`#!/bin/sh … exec … rp cgi`) instead of the
   site: the host doesn't run CGI programs (common on LiteSpeed shared plans, Hostinger's
   included). Switch to the PHP bridge, which starts RustPress through PHP (about 10 ms a page):
   ```sh
   ~/rustpress/rp cgi-setup --public ~/public_html --root ~/rustpress/site --php --force
   ```
   It writes `rp.php`, an `.htaccess` that sends every address to it (and hides the start
   scripts), and a `.user.ini` so uploads reach RustPress untouched. It needs PHP's `proc_open`
   (allowed on most hosts; if not, the page says so).

   **`GLIBC_2.39 not found`** (or another `GLIBC_` version) when running `rp`: that's a build
   made on a newer Linux. Use the release download `rp-linux-x86_64`: it's fully static and runs
   on any Linux.
4. **Open your domain**: the setup wizard starts. Pick SQLite (simplest) or your host's MySQL
   database (create it in the panel first; the wizard asks for its name, user and password).
5. **Add a cron job** (hPanel › Advanced › Cron Jobs; cPanel › Cron Jobs), every minute (every 5
   minutes if your host allows no less), with the command `rp cgi-setup` printed, like:
   ```
   * * * * * /home/you/rustpress/rp cron run --root /home/you/rustpress/site >/dev/null 2>&1
   ```
   This publishes scheduled posts, sends queued email, runs plugins' background jobs (and their
   retries), cleans up and checks for updates. Without it, RustPress does the same after visits
   (at most once a minute), so a quiet site may be late. Hosts that only allow web requests:
   `curl -fsS https://your-domain/rp-cron >/dev/null`.

**Updating:** Dashboard › Updates works as usual, or `~/rustpress/rp update` over SSH. Running
FastCGI processes finish their requests and the web server starts the new version.

**nginx, Caddy, IIS** (your own server, if you prefer FastCGI over a reverse proxy): run
`rp cgi --root /srv/site --fcgi-listen 127.0.0.1:9000` (or `unix:/run/rustpress.sock`) as a
service with automatic restart, and point the web server at it. nginx:
`location / { include fastcgi_params; fastcgi_param REQUEST_URI $request_uri; fastcgi_param HTTP_AUTHORIZATION $http_authorization; fastcgi_keep_conn on; fastcgi_pass 127.0.0.1:9000; }`.
Caddy: `reverse_proxy 127.0.0.1:9000 { transport fastcgi }`. IIS: use URL Rewrite + ARR as a
reverse proxy to `rp serve` (IIS's own FastCGI isn't supported). On a server of your own,
`rp serve` behind a reverse proxy is simpler and just as fast.

### What works on shared hosting, and what to do instead

| | FastCGI | plain CGI | instead |
|---|---|---|---|
| Pages, admin, REST API, editor, media, comments, users, imports | yes | yes | |
| Theme demos (Appearance › Demos) | yes | yes (the import runs in the request; per demo at most 500 items, 150 media files, 60 MB) | |
| Page cache | yes (memory + files) | yes (files, shared by every request) | add Redis if your host has it (`cache_url`) |
| JavaScript and WebAssembly plugins | yes | yes | |
| PHP plugins | yes (kept running) | yes, slower (PHP starts for each call) | prefer JavaScript plugins on plain CGI |
| Node.js / Python / other service plugins (`runtime: http`) | yes, while the process lives | **no** | a JavaScript (`js`) version, or a VPS |
| Scheduled tasks, email queue | yes | after visits, or with the cron job | **add the cron job** |
| AI agents (Claude, OpenAI, Gemini APIs) | yes | yes: each chat turn runs in its own background process | |
| AI agents through command-line tools (Claude Code CLI…) | only if the tool is installed on the host (rare) | same | use an API key provider, or run them on your computer |
| Building WebAssembly plugins from Rust (needs Rust) | not on shared hosting | no | build on your computer (`rp plugin build`), upload the .zip |
| Tailwind theme builds (downloads a program) | usually works | usually works | build on your computer, upload the theme |
| Updates without downtime | yes | yes (each request starts the new version) | |
| Static publishing (Tools › Static publishing) | yes | yes, but a big site may take longer than a request may run | `rp publish` from cron or SSH |

Two things your host may limit: **how long a background process may run** (some hosts stop long
AI chats; send a message to continue, or work on your computer) and **how many processes you
may have** at once (heavy traffic on plain CGI; FastCGI uses one).

### Work on your computer, publish to the host

Anything heavy is easier on your own computer: run RustPress there (`rp serve`), let the AI
agents build and test themes and plugins, then move the result:

* **Themes and plugins:** Appearance › Themes or Plugins › **Export** (a .zip) on your computer,
  then **Upload** on the host (or `rp theme export` / `rp plugin export` and `rp theme install` /
  `rp plugin install`).
* **Content:** Tools › Export on your computer, Tools › Import on the host (WordPress XML, with
  media).
* **Everything:** `rp backup` makes one zip of every theme and plugin.
* **No host at all:** publish a static copy to GitHub Pages, Netlify or Cloudflare Pages
  ([Static publishing](#static-publishing)).

## 7. Windows, macOS and Android

Updates work the same on both: **Dashboard › Updates** or `rp update`. macOS switches over without
downtime like Linux; on Windows the new version is installed and takes effect when the service
restarts (a few seconds).

**Windows:** run `rp.exe serve --root C:\sites\mysite --listen 127.0.0.1:8080`. To start it with
the machine, use [NSSM](https://nssm.cc/) (`nssm install RustPress C:\rustpress\rp.exe serve --root C:\sites\mysite --listen 127.0.0.1:8080`)
or Task Scheduler (*At startup*, *Run whether user is logged on or not*). Use IIS with
Application Request Routing, or Caddy for Windows, as the HTTPS front.

**macOS:** run it with `launchd`. Save this as `~/Library/LaunchAgents/com.rustpress.mysite.plist`
and load it with `launchctl load ~/Library/LaunchAgents/com.rustpress.mysite.plist`:

```xml
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>com.rustpress.mysite</string>
  <key>ProgramArguments</key><array>
    <string>/usr/local/bin/rp</string><string>serve</string>
    <string>--root</string><string>/Users/you/sites/mysite</string>
    <string>--listen</string><string>127.0.0.1:8080</string>
  </array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
</dict></plist>
```

**Android (Termux):** the install script picks the `android-arm64` build by itself and puts `rp`
in `$PREFIX/bin` (from 0.1.19). The Linux ARM build stops with `unexpected e_type: 2`, because
Android only starts programs built for its own system. `rp update` keeps to the Android build.
```sh
pkg install curl
curl -fsSL https://raw.githubusercontent.com/Witsberry/RustPress/main/install.sh | sh
rp serve --root ~/mysite --listen 127.0.0.1:8080
```
By hand: download `rustpress-<version>-android-arm64.tar.gz`, `tar xzf` it, and move `rp` into
`$PREFIX/bin`.
Open `http://127.0.0.1:8080` on the phone. Good for trying RustPress and working offline. Limits:
plugins that run as programs (PHP, Python, Node) are refused, because RustPress has no sandbox
for them on Android (allow them under Tools › Site Health only for code you trust); JavaScript and
WebAssembly plugins work. Android may stop Termux in the
background: `termux-wake-lock` keeps it running.

## 8. After setup

### Moving content from WordPress

1. In WordPress: **Tools › Export › All content**, and download the `.xml` file.
2. Here: **Tools › Import**, upload it (a `.zip` of it works too), choose what happens to authors,
   and keep *Download and import file attachments* on. If the old site runs on this computer or
   your local network (`localhost`, `192.168.…`), also tick *The old site is on this computer or
   my local network*; otherwise downloads only go to public addresses.
3. The import runs in the background with a progress bar; you can leave the page. Posts, pages,
   comments, categories, tags, custom fields, menus, featured images and authors come across, and
   attachments land in the Media Library with thumbnails, with the links in your content
   updated. Running it again is safe: what's already there is skipped.

From the shell (handy for big sites, or over SSH):

```sh
rp import export.xml --root /srv/mysite
rp import export.xml --author admin --root /srv/mysite          # everything to one user
rp import export.xml --no-attachments --root /srv/mysite        # content only
rp import export.xml --allow-local-attachments --root /srv/mysite   # old site on this machine or LAN
rp export-content site.xml --root /srv/mysite                   # the other way round
```

To move a whole WordPress site with its users, passwords, settings, theme and plugins instead,
follow [Moving from WordPress (the whole site)](#moving-from-wordpress-the-whole-site). Themes on
their own: Appearance › Add New Theme converts WordPress theme zips.

### Moving from WordPress (the whole site)

RustPress runs on the WordPress database and `wp-content` folder as they are: content, users and
passwords, menus, settings and the plugins' own tables. Then **Tools › Migrate from WordPress**
rebuilds the theme and plugins natively, with an AI agent that asks you before each change.
Nothing in the old data is deleted, and the old folder is kept as a backup.

**1. Back up, and work on a copy.** Save the WordPress database and the `wp-content` folder
(`mysqldump --single-transaction DB_NAME > wordpress.sql` and a copy of the folder, or your
host's backup). Then load the dump into a new, empty database for RustPress
(`mysql NEW_DB < wordpress.sql`). WordPress keeps running untouched until you switch over, and
changes you try here (such as the site address in step 7) don't reach it. Just want to look
first? See [Read-only (shadow) mode](#read-only-shadow-mode).

**2. Install RustPress** on the new server: [4. Host it on a server](#4-host-it-on-a-server),
[Docker](#5-docker-and-container-platforms) or [shared hosting](#6-shared-hosting-cgi-and-fastcgi).
Start it once (`rp serve --root /srv/mysite`); it prints the setup address with its key. Don't
finish the wizard yet.

**3. Copy the `wp-content` folder** into the site folder, next to `rp-config.toml`:

```sh
rsync -a old-server:/var/www/html/wp-content/ /srv/mysite/wp-content/
sudo chown -R rustpress:rustpress /srv/mysite/wp-content     # the user RustPress runs as
```

From shared hosting: download it as a zip from the file manager, then upload and unzip it there.

**4. Find the database details** in the old site's `wp-config.php`: `DB_NAME`, `DB_USER`,
`DB_PASSWORD`, `DB_HOST` and `$table_prefix` (usually `wp_`). Use the copy from step 1 if you
made one. A database on another server must accept connections from the new one (in its host's
control panel: "Remote MySQL", or the server's `bind-address` and user host); copying the
database to the new server is usually simpler.

**5. Connect the database.** In the setup wizard, **Step 1: Database**, choose *MySQL / MariaDB*
and enter the name, user, password, host and table prefix. Under *Moving a WordPress site?*, the
*WordPress content folder* is `wp-content` (already filled in when the folder from step 3 is
there; a full path works too). RustPress checks the folder, sees the existing site and skips
Step 2: there is no new administrator to create. Or write it in `rp-config.toml` yourself:

```toml
database_url = "mysql://USER:PASSWORD@HOST:3306/DB_NAME"   # @ : / in the password: %40 %3A %2F
table_prefix = "wp_"
content_dir  = "wp-content"
```

**6. Check the folder is in use.** Uploads, and every `/wp-content/…` link in old content, now
work. Without the wizard: set `content_dir = "wp-content"` in `rp-config.toml` (relative to the
site folder, or a full path) and restart (`sudo systemctl restart rustpress`, or stop and start
`rp serve`).

**7. Log in** at `/rp-login` with your WordPress username and password: every user keeps their
password (WordPress's hashes from every version are accepted). The database still holds the old
domain, and signing in or following links would take you there. When you try the site at another
address, the wizard says so after connecting and shows the two commands to run first
([Site address](#site-address)); on the copy only, never on the database the live WordPress site
uses:

```sh
rp option set siteurl http://new-server:8080 --root /srv/mysite
rp option set home http://new-server:8080 --root /srv/mysite
```

**8. Install RustPress plugins that replace WordPress ones (optional).** Have a RustPress plugin
built to do what a WordPress plugin does (a shop, forms, bookings, SEO), from its author or made
earlier with an agent? Install and activate it now, before the migration: **Plugins › Add New
Plugin**, or `rp plugin install plugin.zip --activate --root /srv/mysite`. A plugin made to work
on the old plugin's data lists those tables in its `plugin.json` (`"tables"`) and asks for the
`tables` permission; you see the list when installing. Leave the WordPress plugin as it is; the
agent plans what happens to it.

**9. Tools › Migrate from WordPress** lists what came along: the site's name, address,
permalinks and menus, the active theme and its Customizer settings, each plugin (active in
WordPress, files present, how RustPress covers it, its tables, settings, shortcodes and content
types in use), page builder pages (Elementor and its theme-builder templates, Divi, WPBakery,
Beaver Builder, Bricks, Oxygen and theme builders such as Avada) with the widget types in use,
what themes carry inside them, mu-plugins, drop-ins, subsites and every extra table with its row
count. Nothing there changes your data. Secret keys, passwords and tokens in the WordPress
settings are hidden from AI agents; enter them yourself in the settings screens.

**10. Migrate with AI** opens the AI chat with the request already typed in. Before sending it,
add what you want, in your own words. For a plugin from step 8:

> Use the installed *Acme Shop* plugin instead of WooCommerce. It works on WooCommerce's tables:
> don't rebuild the shop, map its settings and check the orders and products show.

The agent recommends rebuilding only what the site uses (or full parity, your choice), rebuilds
the theme and the plugins you didn't replace natively, keeps every address and reads the old
plugin tables where they are. Each change waits for your approval, including converting SEO
titles and descriptions and importing redirects from the SEO and redirect plugins (their data is
kept). WordPress PHP themes can't be activated as they are (they would show broken). WordPress plugins
are off in RustPress until replaced; their data stays where it is. A small classic plugin that
uses common WordPress functions can be turned on under **Plugins** to run through the PHP SDK
(large ones such as WooCommerce, Yoast or Elementor won't activate).

**11. Finish migration.** When the new site looks and works like the old one, **Finish
migration** (on that screen, or proposed by the agent) moves the site into `rp-content`:
- installs the RustPress themes and plugins (and the active plugins) into `rp-content/themes`
  and `rp-content/plugins` through the normal install checks;
- **copies** uploads and RustPress's own data (agent chats, workspaces, plugin files,
  languages, logs) into `rp-content`. Files already there with the same size and hash are
  skipped, links are refused, files it can't read are listed and skipped. It runs in the
  background a slice at a time and picks up where it stopped after an interruption (Resume
  on the screen if the server stopped mid-run);
- copies a SQLite database that lives in the old folder with SQLite's backup API, holding its
  write lock until the restart so nothing written meanwhile is lost (MySQL, MariaDB and
  Postgres stay where they are);
- sets `content_dir = "rp-content"` (and `database_url`) in `rp-config.toml` and restarts.

It refuses when the two folders are the same or one is inside the other, when the disk lacks
the space, in read-only mode, with `disallow_file_mods`, or while the active theme is still a
WordPress one. A SQLite database in the old folder is copied by the running site, not by
`rp cron run`; more than 2 million files is left to the host's tools (rsync). `/wp-content/…`
links in old content keep working.

**12. Go live.**
1. Stop changes on the old site (a maintenance plugin, or lock the admin). Anything written in
   WordPress after your copy in step 1 isn't here. Don't load a new dump over RustPress's
   database: it would replace the settings made here since (theme, plugins, approved changes).
   New posts and pages: WordPress *Tools › Export*, then **Tools › Import** here (what's already
   here is skipped). Anything else (orders, form entries): enter it here, so keep the time
   between the copy and the switch short on a busy site.
2. Set the real address under **Settings › General** (both fields), or with `rp option set`,
   then update links in content that still use the old one ([Site address](#site-address)).
3. Point the domain at the new server (the DNS `A`/`AAAA` record, or the host's domain
   settings) and set up HTTPS ([Caddy](#https-with-caddy-easiest) or
   [nginx](#https-with-nginx)).
4. Check the home page, a post, an archive, a form and the admin login on the real domain.
   Then turn the old WordPress site off.

**13. Clean up later.** The old `wp-content` folder is left exactly as it was, as a backup.
Delete it, and the WordPress server, once you are happy with the new site.

### Read-only (shadow) mode

Try RustPress on a WordPress site without risk: point it at a copy of the WordPress database, or
even the live one, and browse the site. RustPress changes nothing in that database or in the
uploads folder.

```sh
rp serve --read-only --root /srv/shadow       # or read_only = true in rp-config.toml, or RP_READ_ONLY=1
```

In `rp-config.toml` set `database_url` to the WordPress database and `table_prefix` to its prefix
(usually `wp_`); `content_dir` can point at the WordPress `wp-content` folder for its uploads.

- **The database is read-only at the connection:** SQLite is opened read-only, MySQL/MariaDB
  sessions run `SET SESSION TRANSACTION READ ONLY`, Postgres connections start with
  `default_transaction_read_only = on`. RustPress also stops every write before it reaches the
  database; a write that fails just doesn't happen (no crash).
- **Nothing is set up:** no tables are created or changed at startup. Without RustPress's own
  tables (redirects, background jobs) those features are off. If the posts, options, users or
  term tables are missing, it refuses to start and says which one.
- **What works:** pages, posts, archives, search, feeds, sitemaps, the REST API for reading
  (GET), and media files. Plugins still run to draw pages; anything they try to save fails.
- **What doesn't:** signing in (sessions need writes), the admin, comments (the form isn't shown),
  forms, and every change: other requests (POST, PUT, DELETE…) get "This site is in read-only
  mode" with status 503 and `Retry-After` (JSON for the REST API). Off as well: scheduled tasks
  and background jobs, scheduled posts going live, mail, visitor stats and redirect hit counts,
  update checks, automatic rollback, AI agents and MCP, imports, theme and plugin installs,
  site-icon and Tailwind builds. Command-line commands that change the site refuse to run.
- **On disk:** no log files (the log goes to standard error) and nothing in the content folder,
  except that plugin programs may keep compiled code and temporary files in
  `rp-content/cache`. The server's `rp.pid` sits in the site folder as usual. A SQLite database in
  WAL mode needs its `-wal` and `-shm` files to exist or its folder to be writable.

As a second lock, give RustPress a database user that may only read, for example on MySQL:
`GRANT SELECT ON wordpress.* TO 'rp_shadow'@'localhost';` (Postgres: `GRANT SELECT ON ALL TABLES
IN SCHEMA public TO rp_shadow;`). Then even a bug can't write.

### Email

Password resets, comment notices and plugin mail go out in the background. Set up sending under
**Settings › Email**: SMTP (your email provider, or a service such as Postmark, Mailgun, Amazon SES
or Resend) or the server's `sendmail`. Use *Send test email* to check it.

Until then, email is set to *log only*: the log shows who an email was for and its subject, never
its text (that would put password-reset links where agents and the host's error log can read them).
Locked out with no email set up: `rp user password LOGIN -`.

### Site address

The address saved at setup is used for every link. To move the site to a new domain, or from
`http://` to `https://`, change *Software Address* and *Site Address* under **Settings › General**,
or from the shell:

```sh
rp option set siteurl https://example.com --root /srv/mysite
rp option set home https://example.com --root /srv/mysite
```

Links already saved in content (images and links in posts, builder layouts, menus, widgets,
theme settings) still use the old address. After a move, **Settings › General** offers to count
them and update them all ("Update links"). From the shell (`--dry-run` only counts):

```sh
rp search-replace https://old.example https://example.com --dry-run --root /srv/mysite
rp search-replace https://old.example https://example.com --root /srv/mysite
```

Given two addresses, it also updates the `http://`, `https://` and `//old.example` forms, and the
escaped forms builders and share links store. It only matches whole addresses
(`old.example.com.au` is left alone) and keeps PHP-serialized settings readable. It changes posts,
meta, terms, comments, users and settings, but not plugins' own tables, the site address settings
themselves, or keys. Back up the database first. Any other text is replaced exactly as given.

### AI agents

Open **AI › Agents**, pick a provider (Claude, OpenAI, Gemini, any OpenAI-compatible endpoint such
as OpenRouter or a local Ollama), paste an API key and choose a model. Keys are stored encrypted
with the site's `secret_key` and never shown again. Set a daily token limit there to cap costs.
Only administrators can use agents, and every change they make to the live site waits for your
approval (**AI › Changes**) and can be rolled back.

What you type, and the site content an agent reads, is sent to the provider you chose. Use a local
model (Ollama, LM Studio) if nothing may leave the server. Agents see that a secret key, password or
token in the settings is set, never its value: enter secrets in the settings screens, never in a
chat (SECURITY.md › AI agents and MCP has the limits).

### Plugin and theme directory

Plugins › Add New and Themes › Add New open on the RustPress directory; Dashboard › Updates
lists new versions. How sites check what they install: SECURITY.md › Plugin and theme directory.

- **Outgoing HTTPS it needs:** `raw.githubusercontent.com` (the signed list), `github.com` and
  the `*.githubusercontent.com` addresses its downloads redirect to. Publishing and sending
  changes to a publisher also need `api.github.com` and `uploads.github.com`.
- **Unreachable** (no internet, a firewall): the screens say the directory can't be shown and
  uploading a .zip still works. Sites use the last list they got for up to a week, and an admin
  page waits for the directory (up to 8 seconds) at most once every 10 minutes.
- **Turn it off:** `RP_DIRECTORY=off`.
- **Customized copies:** each install keeps an untouched copy in
  `rp-content/directory-base/` (never served), to tell which files the site changed and to merge
  updates.
- **Your own directory** (a company's): build and sign a list with
  `rp directory build ENTRIES OUT [--previous OLD] [--assets DIR]` and `rp directory sign` (the
  directory repository's README). `--assets` writes each package's screenshot and README to
  `DIR/assets/<sha256>.webp|.md`. Host `index.json`, `index.json.sig` and `assets/` together, then set `RP_DIRECTORY_URL` to the `index.json` address and
  `RP_DIRECTORY_KEY` to its public key. It may be on your internal network, and its downloads
  may use plain `http://` there (the checksum and signatures still guard them).

### Logs

**Tools › Logs** shows what went wrong, day by day: plugin failures and PHP errors, theme and
template errors, database errors, crashes, failed emails and scheduled events, update problems,
and JavaScript errors from visitors' and admins' browsers (only from the site's own pages,
rate-limited). Plugins add their own entries (`rp.log(msg, 'error')`, `rp_log()`, `log()`).
Filter by level, source and text, download a day, or press *Ask an agent* to hand an error to an
AI agent, which can also read the log itself (`read_logs`).

The files are in `rp-content/logs/` (one per day, split into parts of `log_max_lines` lines),
never served on the web, with passwords, tokens and keys masked. Logs older than 30 days are
removed by the daily cleanup; *Manage logs* deletes a day or everything (the deletion is itself
logged). The same lines also go to standard error (`journalctl -u rustpress`).

### Headless (another front end)

**Settings › Headless** connects a front end built with Next.js, Astro or similar: its address
(turning on headless mode redirects pages here to it and points links there), the browser origins
allowed to call the API, the front end's preview page, and webhook URLs (each gets a signing
secret, shown once). Keep application passwords for drafts and writing on the front end's server,
never in browser code. Put this server behind HTTPS like any other. The README has a Next.js
example for verifying webhooks and showing previews.

### Speed

Pages for logged-out visitors are cached in memory and served in well under a millisecond; the
cache empties itself the moment content, comments, users or public settings change, and entries
expire after 10 minutes (`rp option set rp_page_cache_ttl 300` to change, `rp option set
rp_page_cache 0` to turn it off). Logged-in users, commenters and protected posts always get a
fresh page, and search results aren't cached (most are asked for once; a search's matches are
kept until content changes instead). On SQLite, searches use a trigram index of post titles,
excerpts and content (`{prefix}posts_search`), so they read only the posts that can match. It
takes about three times the space of the posts' text (plan the disk: 100,000 posts of 1 KB grow
the database by about 300 MB) and each post save updates it. A new site has it at once; on an
existing large site it is filled in the background, about 1,000 posts a second in short steps
that let other writes through, and searches read every post until it is complete (same results).
`rp option set rp_search_index 0` removes it at the next start. Responses are gzip/brotli-compressed, and HTML and theme CSS are minified safely
(`rp option set rp_minify 0` to turn that off). Logged in as an administrator, each page carries a
`Server-Timing` header (database queries, database time, plugin calls and their time, total) that
the browser shows under DevTools › Network › Timing; `RP_LOG_QUERIES=1` prints every query
with its time and `RP_LOG_PLUGIN_CALLS=1` every plugin call with its cost.

**A CDN (Cloudflare).** The page cache makes the server answer in under a millisecond, but a
visitor far from the server still waits for the trip there and back (often 100–300 ms, more
with a new TLS connection). Let a CDN keep pages near visitors: **Settings › Speed** › "Let the
CDN keep pages for", plus Cloudflare purging and the Cache Rule shown there. Public pages then
carry `Cache-Control: public, max-age=0, s-maxage=…`; pages for logged-in people and commenters
carry `private, no-store` and are never kept.

**Redis, Valkey or Memcached.** One server needs nothing: the cache lives in memory. With several
RustPress servers behind a load balancer, or for a cache that survives restarts, point them all at
one cache server in `rp-config.toml`:

```toml
cache_url = "redis://:password@10.0.0.5:6379/0"   # or valkey://…, rediss:// / valkeys:// (TLS), memcached://10.0.0.6:11211
```

Or set it in the admin: **Settings › Speed › Cache server** (test the connection, then Save; RustPress
restarts on it without dropping requests). Cached pages are then shared by every server, and a change on one invalidates them on all (within a
second). Plugins' object caches (`wp_cache_*`, transients, `wp.cache`) live there too. Keys are
prefixed per site, so several sites can share one cache server. `rp cache status` checks the
connection and `rp cache flush` makes every cached page stale; Tools › Site Health shows it too. If
the cache server goes down, pages are simply rendered without it (logged once, retried every 30
seconds). Memcached has no passwords here: keep it on a private network, or use Redis/Valkey with
`requirepass`.

**PHP plugins** run in a long-lived PHP process with OPcache on (compiled code stays in memory;
edited files are picked up within 2 seconds); in per-call mode compiled code is kept on disk in
`rp-content/cache/php-opcache`. The JIT is off by default (plugins are mostly string and I/O work,
and it conflicts with debugging extensions); turn it on, or set any other php.ini value, with
`php_options = ["opcache.jit=tracing", "opcache.jit_buffer_size=32M"]`.

### Benchmarks

`rp bench` measures how fast this build of RustPress serves pages on this machine. Numbers depend
on the CPU, the disk and the build, so run it on your own server; the reference numbers below
show what one ordinary laptop does. Run it yourself:

```sh
rp bench                       # a table
rp bench --json                # the same, for scripts
rp bench --requests 5000 --concurrency 16
```

What it does:

- Builds a throwaway site in a temporary folder (SQLite) with 10,000 posts, 50,000 comments,
  10 categories, 40 tags and 5 pages. The content is the same on every run (`--posts` and
  `--comments` change the sizes). The folder is deleted afterwards. It never touches the site in
  the current folder or `$RP_ROOT`.
- Sends the requests through RustPress's request handler on several threads, inside the one
  process (no network or HTTP layer, so the numbers are what RustPress itself can do; a real
  server adds the proxy and the connection on top). Each test sends `--requests` requests
  (default 2,000) at `--concurrency` (default 8), after a short warm-up:
  - `cached_home`: the front page, served from the page cache;
  - `uncached_single`: a different post each time, rendered (no page cache);
  - `archive_page_50`: page 50 of the biggest category, rendered (it exists from about 5,000
    posts; with fewer it answers "not found", counted as errors);
  - `search`: a search, rendered;
  - `rest_posts`: `/wp-json/wp/v2/posts`;
  - `admin_dashboard`: the Dashboard, signed in as the administrator.
- `--all` adds every other kind of page (front page, page, category, tag, author, month, not
  found, feeds, sitemap, robots.txt), the REST routes (index, a post, pages, categories, tags,
  comments, users, media, search, types) and the admin screens (posts, pages, editing a post, a
  new post, comments, media, categories, users, profile, settings, plugins, themes, menus, widgets,
  Site Health), each with a quarter of `--requests`. `--only a,b` runs just those tests.
- Reports requests per second, the 50th, 95th and 99th percentile response times, any answer
  other than 200 as an error, and the process's peak memory (Linux: `VmHWM`; it includes building
  the site).

`rp bench --root /path/to/site` measures an existing site instead, opened read-only: nothing is
written, so the signed-in test is skipped. Compare numbers only between runs on the same machine,
and use a release build (the downloaded `rp` is one).

`rp bench --database mysql://user:pass@host/db` (or `postgres://…`) seeds the same site into that
MySQL or PostgreSQL database instead, under a new random table prefix (`rpbench…_`), and drops
those tables afterwards; no other table is touched. Use an empty database made for it.

`rp bench --keep DIR` keeps the seeded site in `DIR` (a new folder; an existing one is never
replaced), so it can be served with `rp serve --root DIR` and measured over HTTP with a load tool
such as `wrk` or `oha`, proxy and connections included.

#### Reference numbers (0.1.23)

Measured on a Lenovo IdeaPad Slim laptop: Intel Core i5-12450H (12 threads), 16 GB, Linux 7.0,
the `dist` build (42 MB), on 2026-12-05. MySQL 8.0 and PostgreSQL 16 ran untuned on the same
laptop, reached over TCP on 127.0.0.1. Requests per second, higher is better.

Inside the process (`rp bench --all --posts 2000 --comments 10000 --requests 1000 --concurrency 8`,
plus `--database mysql://…` or `postgres://…`):

| test | SQLite | MySQL | PostgreSQL |
|---|---:|---:|---:|
| front page from the page cache (`cached_home`) | 427,000 | 379,000 | 347,000 |
| a post, rendered (`uncached_single`) | 7,400 | 980 | 720 |
| a post with its comments | 7,600 | 680 | 710 |
| front page, rendered | 6,700 | 1,160 | 1,950 |
| category page | 4,500 | 670 | 1,190 |
| search | 6,200 | 740 | 1,090 |
| REST posts list | 12,000 | 1,390 | 2,250 |
| REST one post | 71,900 | 2,560 | 4,460 |
| REST comments | 77,300 | 6,590 | 9,600 |
| Dashboard (signed in) | 17,600 | 1,420 | 1,000 |
| sitemap | 67,900 | 1,990 | 2,500 |

Over HTTP (`rp bench --posts 10000 --comments 50000 --keep DIR`, then `rp serve --root DIR` and
`wrk -t4 -c64 -d15s` on the same laptop, SQLite):

| test | requests/s | p50 | p99 |
|---|---:|---:|---:|
| front page (page cache) | 58,000 to 66,000 | 0.9 ms | 3.2 ms |
| 500 different posts (page cache warm) | 49,000 | 1.1 ms | 3.6 ms |
| REST posts list | 4,100 | 15 ms | 45 ms |
| a different search each time (never cached) | 3,500 | 17 ms | 50 ms |

Memory of `rp serve` in that test: 22 MB at rest, levelling at about 160 MB under load (the page
cache is capped at 64 MB; the rest is database caches and connections). Runs on a laptop vary by
about 10%; rerun a test before reading much into a small difference.

Why MySQL and PostgreSQL are slower for rendered pages: SQLite runs inside RustPress, so a query
costs microseconds; MySQL and PostgreSQL are separate servers, and each query is a round trip
(about 0.15 to 0.22 ms on this laptop) of the dozens a page makes. Cached pages and most REST
answers don't touch the database and are fast on all three. For a site on one server, SQLite is
the fastest choice; MySQL or PostgreSQL suit a database shared by several servers or one you
already run.

### Optional programs

None of these are needed for a normal site. Install them only for what you use:

| for | install |
|-----|---------|
| plugins written in PHP | `php` (8.1 or later; `sudo apt install php-cli`) |
| plugins written in JavaScript | nothing for sandboxed plugins (`"runtime": "js"`, the default agents use); `node` 18 or later for Node services (`"runtime": "http"`) |
| plugins written in Python | `python3` |
| Tailwind themes (the AI theme builder) | nothing: the Tailwind tool is downloaded once and checked. Offline servers: install `tailwindcss` yourself or set `RP_TAILWIND` |
| agents seeing and testing pages (`browse`, `screenshot_preview`) | optional: Chromium or Google Chrome on the server (`sudo apt install chromium`), or set `RP_CHROME` to its path. AI › Browser shows what was found, tests it and turns it off. Agents browse as visitors: this site's pages only, files from the usual CDNs, nothing sent, no private network addresses. As root (or where Chrome's sandbox can't start) it stays off until you allow running without the sandbox there. Without a browser, previews fall back to the page's HTML/text |
| AI agents through Claude Code or Antigravity CLI (`agy`) | that program, logged in as the user RustPress runs as. Found in the PATH, `~/.local/bin`, `~/.claude/local`, `~/.npm-global/bin`, nvm, cPanel's `~/nodevenv`, Volta, Bun or pnpm; otherwise set the provider's command to the path `which claude` prints (`~/…` works). The Node.js app adds its own `node` and those folders to the PATH. They run with only RustPress's tools (no shell or file access), none of the server's environment and never the database password. Antigravity CLI also runs inside bubblewrap (`sudo apt install bubblewrap`; found only in root-owned system folders such as `/usr/bin`): when the sandbox can't be built there, its chats are refused with the reason; without bubblewrap it runs unconfined and AI › Agents warns (SECURITY.md › AI agents). Codex CLI is not offered: it always keeps a shell that could read the site's secrets; use the OpenAI provider instead |
| building Rust → WebAssembly plugins on the server (AI agents, `rp plugin build`) | Rust for the user RustPress runs as: `curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \| sh`, then `rustup target add wasm32-unknown-unknown` (about 1 GB), and the bubblewrap sandbox (`sudo apt install bubblewrap`); builds are refused without it |

Running a WebAssembly plugin needs nothing; only building one from Rust source needs Rust. You can
also build plugins on another computer and upload them with `plugin.wasm` included.

## 9. Updates

RustPress checks for new releases twice a day (turn that off with `check_updates = false`). When
one is out, the **Dashboard** shows a notice and **Dashboard › Updates** has an *Update* button.
From the shell:

```sh
rp update --check          # is there a newer version?
sudo rp update             # install it (sudo only if the program file belongs to root)
rp version                 # what's running
```

What an update does:

1. Downloads the release for this system from GitHub and checks it against the release's
   `SHA256SUMS.txt`, whose signature must match the RustPress release key built into `rp`.
   An unsigned release, a bad signature or a file that doesn't match is refused.
2. Test-runs the new program; if it doesn't start on this machine, nothing changes.
3. Keeps the current program as `rp.previous` next to it, then puts the new one in its place.
4. Tells every running server started from that file to switch over. Each server lets AI agents
   finish their current run, stops taking new connections, finishes the requests in progress (up
   to 30 seconds), and starts the new version **on the same socket and process ID**. While it
   starts, new visitors wait a moment instead of getting an error: no request is refused or
   dropped. systemd, launchd and supervisor see the same process and don't notice.
5. Waits up to 45 seconds and reports each site: switched, or still on the old version.
   - A site still on the old version is usually waiting for AI agent runs to finish (at most 10
     minutes). It switches by itself once they're done.
   - Otherwise the report gives the exact command to restart it: `sudo supervisorctl restart
     <program>` for supervisor, `sudo systemctl restart <unit>` for systemd.

   `sudo rp update --now` restarts supervisor- and systemd-managed sites at once, even in the
   middle of an agent run. Running `rp update` when you're already up to date still switches any
   site left on the old program. Dashboard › Updates says when its site is behind and has a
   **Switch to the new version now** button.

Database changes a release needs are applied when it starts. Back up first for big updates
(see [Backups](#10-backups)).

**Going back:** put the previous version back and reload:

```sh
sudo cp /opt/rustpress/rp.previous /opt/rustpress/rp && sudo systemctl reload rustpress
```

**Updating by hand** (servers without internet access): download the release elsewhere, copy
`rp` over the old program, then `sudo systemctl reload rustpress`, or send the server `SIGUSR2`
(`kill -USR2 $(cat /srv/mysite/rp.pid)`).

Mirrors: `RP_UPDATE_API` and `RP_UPDATE_REPO` point update checks at another GitHub-compatible
server or repository.

## 10. Backups

**What to back up:** the whole site folder (`rp-config.toml` and `rp-content/`). The config holds
the secret key that encrypts stored AI keys and signs logins, so keep it with the backup.

* **SQLite:** copy the folder while the server is stopped, or take a live copy of the database
  with `sqlite3 rp-content/database.sqlite ".backup backup.sqlite"`.
* **MySQL/MariaDB:** `mysqldump rustpress > rustpress.sql`, plus the site folder for uploads,
  themes and plugins.
* **PostgreSQL:** `pg_dump rustpress > rustpress.sql`, plus the site folder.

Other copies:

* `rp backup` zips every theme and plugin.
* `rp export-content site.xml` writes a WordPress export file with posts, pages, comments and
  media links. **Tools › Import** (or `rp import`) reads it on another site, RustPress or
  WordPress.

**Automatic cleanup.** Once a day RustPress clears what it no longer needs: AI temporary and
build files, uploaded zips after 30 days, AI workspace projects untouched for 30 days once
installed (90 days if never installed; never while a change waits for approval), rollback copies
after 90 days (the newest change of each project always keeps its copy), file-editor backups
after 90 days, posts in the trash and spam after 30 days, auto-drafts after 7 days, and it
rotates logs over 5 MB. **Tools › Site Health** shows what uses space and has *Clean up now*;
`rp cleanup --dry-run` lists what would go, `rp cleanup` does it.

A simple nightly backup with SQLite (add to the `rustpress` user's crontab with `crontab -e`):

```sh
0 3 * * * sqlite3 /srv/mysite/rp-content/database.sqlite ".backup /srv/backups/db-$(date +\%a).sqlite" && tar czf /srv/backups/files-$(date +\%a).tar.gz -C /srv/mysite rp-config.toml rp-content/uploads rp-content/themes rp-content/plugins
```

That keeps one copy per weekday. Copy `/srv/backups` off the server as well.

**Restoring:** stop the server, put the site folder back (and load the SQL dump for MySQL or
PostgreSQL), start the server.

## 11. Several sites on one server

One `rp` program can run any number of sites: each has its own folder, port and service. With a
systemd template, `/etc/systemd/system/rustpress@.service`:

```ini
[Unit]
Description=RustPress site %i
After=network-online.target

[Service]
User=rustpress
WorkingDirectory=/srv/%i
ExecStart=/opt/rustpress/rp serve --root /srv/%i
ExecReload=/bin/kill -USR2 $MAINPID
Restart=on-failure
Delegate=yes

[Install]
WantedBy=multi-user.target
```

Give each site its own `listen` port in its `rp-config.toml` (8080, 8081…), then
`sudo systemctl enable --now rustpress@shop rustpress@blog`, and add one Caddy or nginx block per
domain. One `rp update` switches every site over. Several sites can also share one MySQL or
PostgreSQL database with different `table_prefix` values.

## 12. Security checklist

* Serve the site over HTTPS (Caddy or certbot) and keep RustPress on `127.0.0.1`.
* Run it as its own user (`rustpress`), never as root.
* On a server with systemd, the hardened service in section 4 limits what the process can
  touch even if something in it goes wrong.
* RustPress keeps its secrets to its own account: `rp-config.toml`, the SQLite database and
  backups are created readable by the owner only (600), and `rp-content/logs`, `ai`,
  `ai-workspace` and `cache` folders likewise (700); it resets these on start. If your web server
  reads the site's files through a shared group instead of running RustPress as the site's own
  user, run RustPress as that user (suEXEC, PHP-FPM pool user, the Node.js app's account).
* On production, consider `disallow_file_edit = true` (no code editing from the admin) and, once
  the site is set up, `disallow_file_mods = true` (no installing plugins, themes or updates from
  the admin; `rp update` still works). If nobody needs to paste scripts or embeds into posts,
  `disallow_unfiltered_html = true` limits what a stolen admin or editor session can plant.
* Releases come with a software bill of materials (`rustpress-sbom.cdx.json`, every crate and
  licence) and signed build provenance: `gh attestation verify FILE -R Witsberry/RustPress`.
* Plugins: `js` and `wasm` plugins run sandboxed inside RustPress everywhere. PHP, Python and Node
  plugins run as programs, contained by the OS sandbox on Linux 5.13+: only their own folders
  (no `rp-config.toml`, other plugins or home folders), no network except RustPress's API (Linux
  6.7+; outside calls go through the `network` permission), dangerous system calls blocked. With
  `Delegate=yes` in the service (above) each also gets hard CPU, memory and process limits.
  Tools › Site Health shows what's active. Where there's no sandbox (macOS, Windows, old kernels)
  they don't start unless you allow it there. The Plugins screen shows what each plugin may
  access, and flags plugins that ask for full access.
* Keep RustPress updated and keep backups off the server.
* Use strong administrator passwords; only administrators can use AI agents.

## 13. Reference

### Settings

`rp-config.toml` in the site folder (created on first run with a fresh secret key):

`rp-config.toml` in the site folder (created on first run with a fresh secret key):

| setting | default | what it does |
|---------|---------|--------------|
| `listen` | `127.0.0.1:8080` | address and port; `--listen` overrides it |
| `database_url` | `sqlite://rp-content/database.sqlite` | `mysql://user:pass@host:3306/db`, `mariadb://…`, `postgres://user:pass@host:5432/db`. A server on the same machine (`localhost`, `127.0.0.1`) is reached through its Unix socket when it has one (faster per query; PostgreSQL falls back to TCP if the socket's sign-in rules differ, `RP_DB_TCP=1` keeps TCP; MySQL: `?socket=/path/mysqld.sock` names it) |
| `table_prefix` | `rp_` | database table prefix (a WordPress database usually uses `wp_`) |
| `content_dir` | `rp-content` | themes, plugins, uploads |
| `secret_key` | random | signs logins and encrypts stored keys. Changing it logs everyone out |
| `disallow_file_mods` | `false` | turn off installing and removing themes and plugins |
| `disallow_file_edit` | `false` | turn off the theme and plugin file editors |
| `disallow_unfiltered_html` | `false` | nobody may post raw HTML (scripts, iframes, forms), administrators included: everyone's content is filtered like an author's |
| `safe_mode` | `false` | run without plugins, on the default theme |
| `read_only` | `false` | read-only (shadow) mode: change nothing in the database or content folder (also `--read-only`, `RP_READ_ONLY=1`) |
| `plugin_timeout_secs` | `10` | how long a plugin call may take |
| `php_binary` | found on PATH | PHP program for PHP plugins |
| `php_options` | `[]` | extra php.ini settings for PHP plugins, e.g. `["opcache.jit=tracing", "opcache.jit_buffer_size=32M"]` |
| `cache_url` | (memory) | shared cache: `redis://[user:pass@]host:6379/0`, `rediss://` (TLS), `valkey://`, `valkeys://`, `memcached://host:11211` |
| `plugin_memory_mb` | `512` | a plugin service (PHP, Node, Python) using more memory than this is restarted and flagged as a likely leak; `0` turns the check off |
| `log_max_lines` | `5000` | lines per log file part in `rp-content/logs/` |
| `check_updates` | `true` | look for new releases twice a day |
| `trusted_proxies` | `["127.0.0.1", "::1"]` | proxies whose `X-Forwarded-For` (the visitor's address) is believed: addresses, ranges (`10.0.0.0/8`) or `private`; set `[]` when nothing runs in front of RustPress |
| `debug` | `false` | extra diagnostics in the log |

Reload the server after editing the file (`sudo systemctl reload rustpress`). Environment
variables override it:

| variable | what it does |
|----------|--------------|
| `RP_ROOT` | site folder (instead of `--root`) |
| `RP_DATABASE_URL` | database (instead of `database_url`) |
| `RP_CACHE_URL` | cache server (instead of `cache_url`) |
| `PORT` | listen on `0.0.0.0:$PORT` (container platforms set it) |
| `RP_LISTEN` | address to listen on (instead of `listen`) |
| `RP_SECRET_KEY` | secret key (instead of `secret_key`; 32+ characters) |
| `RP_TRUSTED_PROXIES` | comma-separated proxies: addresses, ranges (`10.0.0.0/8`) or `private` |
| `RP_TABLE_PREFIX` | database table prefix |
| `RP_FCGI_THREADS` | FastCGI worker threads (default: 4 per CPU) |
| `RP_SAFE_MODE=1` | safe mode |
| `RP_PHP` | PHP program for plugins |
| `RP_TAILWIND` | path to a `tailwindcss` program |
| `RP_CHROME` | path to a Chromium/Chrome/Edge program, for the agents' browser (`browse`, `screenshot_preview`) |
| `RP_PHP_PER_CALL=1` | start PHP for every plugin call instead of keeping it running |
| `RP_UPDATE_API`, `RP_UPDATE_REPO` | where update checks look (default: GitHub, `Witsberry/RustPress`) |
| `RP_DIRECTORY=off` | hide the plugin and theme directory |
| `RP_DIRECTORY_URL`, `RP_DIRECTORY_KEY` | use your own directory: its signed `index.json` address and public key |

### Commands

Every command takes `--root DIR` (the site folder; default: `$RP_ROOT` or the current folder).

| command | what it does |
|---------|--------------|
| `rp serve [--listen ADDR] [--safe-mode] [--read-only]` | run the site (`--read-only`: change nothing, see Read-only (shadow) mode) |
| `rp install --url … --title … --user … --password - --email …` | install without the browser (password from standard input or `RP_ADMIN_PASSWORD`) |
| `rp version` | print the version |
| `rp update [--check] [--now]` | check for, or install, the latest release, and switch every site to it (`--now`: restart supervisor/systemd sites at once) |
| `rp option get NAME` / `rp option set NAME VALUE` | read or change a setting |
| `rp user create LOGIN EMAIL - [ROLE]` | add a user (password from standard input; `env` reads `RP_USER_PASSWORD`) |
| `rp user password LOGIN -` | set a user's password (forgotten admin password) |
| `rp plugin list \| activate \| deactivate \| export \| install FILE.zip\|SLUG` | plugins (`install SLUG`: from the directory) |
| `rp theme list \| activate \| build \| export \| install FILE.zip\|SLUG [--convert]` | themes (`install SLUG`: from the directory) |
| `rp backup [FILE]` | zip every theme and plugin |
| `rp db optimize [--revisions N]` | clean and compact the database (also runs weekly) |
| `rp cgi [--fcgi-listen ADDR]` | run under a web server: FastCGI or CGI (see Shared hosting) |
| `rp cgi-setup --public DIR [--force]` | write the start scripts and .htaccess for shared hosting |
| `rp cron run` | run scheduled tasks, due background jobs, cleanup and the update check once (for a cron job) |
| `rp cache status \| flush` | check the cache server; make every cached page stale |
| `rp cleanup [--dry-run]` | clear stale working files, old backups and trash (runs daily by itself) |
| `rp import FILE.xml [--allow-local-attachments]` / `rp export-content [FILE.xml]` | WordPress export files (attachments are downloaded into the Media Library; from public addresses only unless the flag is given, for an old site on this machine or network) |
| `rp export DIR [--base URL]` | the public site as static HTML |
| `rp publish [--dry-run]` | export and push to the repository set in Tools › Static publishing |
| `rp media regenerate` | rebuild image sizes |
| `rp cron list \| run` | scheduled events and background job counts |
| `rp bench [--json] [--requests N] [--concurrency N] [--root DIR] [--keep DIR] [--database URL]` | benchmark a throwaway site (or a site, read-only): requests per second, latency, memory (see Benchmarks in section 8) |
| `rp help` | all commands |

### Signals

| signal | effect |
|--------|--------|
| `TERM`, `INT` (Ctrl+C) | stop: finish requests in progress, stop plugin programs, exit |
| `USR2` | restart without downtime (new program file, new settings) |

The running server's process ID is in `rp.pid` in the site folder.

## 14. Troubleshooting

| problem | fix |
|---------|-----|
| *Address already in use* | another program uses the port. Without `--listen` RustPress moves to the next free port; with `--listen`, pick another port or stop the other program |
| *Error establishing a database connection* | check user, password, host and that the database exists. Test with `mysql -h HOST -u USER -p DATABASE` or `psql` |
| the site broke after a plugin or theme change | open `/rp-admin/safe-mode?on=1` (plugins off and the default theme, for you only), or start with `rp serve --safe-mode`. Changes made by AI agents can be rolled back under **AI › Changes** |
| links point to the wrong address | fix `siteurl` and `home` (see [Site address](#site-address)) |
| uploads fail behind nginx | raise `client_max_body_size` |
| emails don't arrive | **Settings › Email › Send test email** shows the error; the queue retries failed mail for a few hours |
| *No permission to replace …* when updating | the program file belongs to another user: run `sudo rp update`, or move the program into a folder the `rustpress` user owns (see [Install the program](#install-the-program-and-a-site-folder)) |
| a plugin shows *Restarted N times for using too much memory* | it probably leaks memory. Ask the QA Tester agent to review it, or deactivate it. Plugin programs are also capped (PHP 128 MB per process, Node 256 MB heap, WebAssembly 64 MB per call) |
| an update went wrong | go back to `rp.previous` (see [Updates](#9-updates)) |
| an AI chat says *Stopped: the server restarted* | the server was stopped during a run (updates wait for runs, a hard stop doesn't); send a message to continue |
| forgot the admin password | `rp user password admin - --root /srv/mysite`, then type the new password |

Start with **Tools › Logs** (or `rp-content/logs/`). The same lines go to standard error:
`journalctl -u rustpress` under systemd, `docker logs mysite` in Docker.
