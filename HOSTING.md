# Setting up and hosting RustPress

RustPress is one program, `rp` (`rp.exe` on Windows). It contains the web server, the admin,
the default theme and the plugin SDKs. You don't need Rust, PHP, a web server or a database
server to run a site: SQLite is built in.

1. [Download](#1-download)
2. [Try it on your computer](#2-try-it-on-your-computer)
3. [The setup wizard](#3-the-setup-wizard)
4. [Host it on a server](#4-host-it-on-a-server) (Linux with systemd, HTTPS with Caddy or nginx)
5. [Docker](#5-docker)
6. [Windows and macOS servers](#6-windows-and-macos-servers)
7. [After setup](#7-after-setup): email, site address, optional programs
8. [Backups and updates](#8-backups-and-updates)
9. [Configuration reference](#9-configuration-reference)
10. [Troubleshooting](#10-troubleshooting)

## 1. Download

Get the file for your system from the [Releases page](https://github.com/Witsberry/RustPress/releases):

| system | file |
|--------|------|
| Linux, Intel/AMD (any distribution, including Alpine and older ones) | `rustpress-…-linux-x64.tar.gz` |
| Linux, ARM (Raspberry Pi 4/5, AWS Graviton, Ampere) | `rustpress-…-linux-arm64.tar.gz` |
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
(`rp-config.toml`), the database, uploads, themes and plugins. Then open
<http://127.0.0.1:8080/rp-admin/install>.

If port 8080 is taken, RustPress uses the next free one and prints the address. Choose one
yourself with `--listen 127.0.0.1:9000`. Stop the server with Ctrl+C.

## 3. The setup wizard

**Step 1: Database.**

* **SQLite (recommended):** nothing to set up. The database is one file,
  `rp-content/database.sqlite`, and it's easy to back up. It's right for most sites, including
  busy ones.
* **MySQL / MariaDB:** use this when your host provides MySQL, or to run on an **existing
  WordPress database** (enter its name, user, password, host and table prefix, usually `wp_`).
  RustPress uses WordPress's own tables, so the content, users and passwords carry over.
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
    --user admin --password 'a-long-password' --email you@example.com
```

## 4. Host it on a server

A small VPS is enough (1 CPU and 512 MB of memory run a typical site comfortably). The steps
below are for Linux with systemd (Ubuntu, Debian, Fedora, Rocky and similar). RustPress listens
on the server itself, and a reverse proxy in front of it serves the public domain over HTTPS.

### Install the program and a site folder

```sh
sudo install -m 755 rp /usr/local/bin/rp
sudo useradd --system --home /srv/mysite --create-home rustpress
```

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
ExecStart=/usr/local/bin/rp serve --root /srv/mysite --listen 127.0.0.1:8080
Restart=on-failure
# Optional: point at MySQL/PostgreSQL here instead of in rp-config.toml.
# Environment=RP_DATABASE_URL=mysql://user:password@127.0.0.1:3306/rustpress

[Install]
WantedBy=multi-user.target
```

```sh
sudo systemctl daemon-reload
sudo systemctl enable --now rustpress
sudo systemctl status rustpress        # should say "active (running)"
journalctl -u rustpress -f             # the log
```

Scheduled posts, email and other background jobs run inside the server; you don't need a cron job.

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
}
```

Then add a certificate with `sudo certbot --nginx -d example.com`.

Run the setup wizard at `https://example.com/rp-admin/install`. RustPress takes visitors'
real addresses from the proxy's `X-Forwarded-For` header, but only when the proxy runs on the same
machine.

### Firewall

Only the proxy needs to be reachable from outside:

```sh
sudo ufw allow OpenSSH && sudo ufw allow 80,443/tcp && sudo ufw enable
```

Keep `--listen 127.0.0.1:…` so RustPress itself isn't exposed directly.

## 5. Docker

```dockerfile
FROM alpine:3.20
COPY rp /usr/local/bin/rp
VOLUME /site
EXPOSE 8080
CMD ["rp", "serve", "--root", "/site", "--listen", "0.0.0.0:8080"]
```

```sh
docker build -t rustpress .
docker run -d --name mysite -p 127.0.0.1:8080:8080 -v mysite:/site --restart unless-stopped rustpress
```

Put Caddy or nginx in front for HTTPS as above. Inside a container, visitor addresses show as
the proxy's address unless the proxy runs in the same container.

## 6. Windows and macOS servers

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

## 7. After setup

### Email

Password resets, comment notices and plugin mail go out in the background. Set up sending under
**Settings › Email**: SMTP (your email provider, or a service such as Postmark, Mailgun, Amazon SES
or Resend) or the server's `sendmail`. Use *Send test email* to check it.

### Site address

The address saved at setup is used for every link. To move the site to a new domain, or from
`http://` to `https://`, change *Software Address* and *Site Address* under **Settings › General**,
or from the shell:

```sh
rp option set siteurl https://example.com --root /srv/mysite
rp option set home https://example.com --root /srv/mysite
```

### Optional programs

None of these are needed for a normal site. Install them only for what you use:

| for | install |
|-----|---------|
| plugins written in PHP | `php` (8.1 or later; `sudo apt install php-cli`) |
| plugins written in JavaScript | `node` (18 or later) |
| plugins written in Python | `python3` |
| Tailwind themes (the AI theme builder) | nothing: the Tailwind tool is downloaded once and checked. Offline servers: install `tailwindcss` yourself or set `RP_TAILWIND` |
| AI agents through Claude Code, Gemini CLI or Codex | that program, logged in as the user RustPress runs as. API providers need only a key |

WebAssembly and Rust plugins need nothing.

## 8. Backups and updates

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

**Updating:** download the new release, replace the program, restart:

```sh
sudo install -m 755 rp /usr/local/bin/rp && sudo systemctl restart rustpress
```

Database changes, if any, are applied on start. Take a backup first.

## 9. Configuration reference

`rp-config.toml` in the site folder (created on first run with a fresh secret key):

| setting | default | what it does |
|---------|---------|--------------|
| `listen` | `127.0.0.1:8080` | address and port; `--listen` overrides it |
| `database_url` | `sqlite://rp-content/database.sqlite` | `mysql://user:pass@host:3306/db`, `mariadb://…`, `postgres://user:pass@host:5432/db` |
| `table_prefix` | `wp_` | database table prefix |
| `content_dir` | `rp-content` | themes, plugins, uploads |
| `secret_key` | random | signs logins and encrypts stored keys. Changing it logs everyone out |
| `disallow_file_mods` | `false` | turn off installing and removing themes and plugins |
| `disallow_file_edit` | `false` | turn off the theme and plugin file editors |
| `safe_mode` | `false` | run without plugins, on the default theme |
| `plugin_timeout_secs` | `10` | how long a plugin call may take |
| `php_binary` | found on PATH | PHP program for PHP plugins |
| `debug` | `false` | extra diagnostics in the log |

Restart the server after editing the file. Environment variables override it:

| variable | what it does |
|----------|--------------|
| `RP_ROOT` | site folder (instead of `--root`) |
| `RP_DATABASE_URL` | database (instead of `database_url`) |
| `RP_SAFE_MODE=1` | safe mode |
| `RP_PHP` | PHP program for plugins |
| `RP_TAILWIND` | path to a `tailwindcss` program |

## 10. Troubleshooting

| problem | fix |
|---------|-----|
| *Address already in use* | another program uses the port. Without `--listen` RustPress moves to the next free port; with `--listen`, pick another port or stop the other program |
| *Error establishing a database connection* | check user, password, host and that the database exists. Test with `mysql -h HOST -u USER -p DATABASE` or `psql` |
| the site broke after a plugin or theme change | open `/rp-admin/safe-mode?on=1` (plugins off and the default theme, for you only), or start with `rp serve --safe-mode`. Changes made by AI agents can be rolled back under **AI › Changes** |
| links point to the wrong address | fix `siteurl` and `home` (see [Site address](#site-address)) |
| uploads fail behind nginx | raise `client_max_body_size` |
| emails don't arrive | **Settings › Email › Send test email** shows the error; the queue retries failed mail for a few hours |
| forgot the admin password | `rp user create newadmin you@example.com 'new-password' administrator --root /srv/mysite`, log in, and reset the old account |

Logs go to standard error: `journalctl -u rustpress` under systemd, `docker logs mysite` in Docker.
