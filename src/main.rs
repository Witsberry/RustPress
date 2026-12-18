//! RustPress — WordPress core rebuilt in Rust.
//!
//!   rp serve    [--root DIR] [--listen 127.0.0.1:8080 | --port 8080] [--safe-mode] [--read-only]
//!                                            (--read-only: browse the database without changing it)
//!   rp install  --url URL --title TITLE --user NAME --password - --email EMAIL (password from stdin or RP_ADMIN_PASSWORD) [--no-sample] [--private]
//!   rp export   OUT_DIR [--base URL]        static HTML copy of the public site (URL: where it will be hosted)
//!   rp publish  [--dry-run]                 export and push to the Git repository set in Tools › Static publishing
//!   rp plugin   list | activate SLUG | deactivate SLUG | export SLUG [FILE] | install FILE|SLUG [--replace] [--activate]
//!                                            (SLUG: from the RustPress directory, signed and checked)
//!               build DIR|SLUG               compile a Rust plugin to plugin.wasm (needs Rust + the wasm32 target)
//!               keygen OUT_FILE              make a publisher signing key (Ed25519, PKCS#8, owner-only file)
//!               sign KEY_FILE DIR|ZIP        sign a plugin or theme folder or zip (adds rp-signature.json)
//!   rp theme    list | activate SLUG | build SLUG (Tailwind) | export SLUG [FILE] | install FILE|SLUG [--replace] [--activate] [--convert]
//!   rp directory build ENTRIES OUT [--previous OLD] [--assets DIR] | sign KEY index.json | check ENTRY…   (directory repository CI)
//!   rp backup   [FILE]                       every theme and plugin in one zip
//!   rp import   FILE.xml [--author LOGIN] [--no-attachments]   WordPress export file (WXR)
//!   rp export-content [FILE.xml] [--content post|page|all]      WordPress export file
//!   rp media    regenerate                   rebuild image sizes (after changing Settings › Media)
//!   rp cron     list | run                   scheduled events and background jobs (rp serve runs them by itself;
//!                                            without it, run `rp cron run` every minute from a system cron job)
//!   rp option   get NAME | set NAME VALUE
//!   rp search-replace OLD NEW [--dry-run]  replace text in content, meta, terms, comments and settings
//!                                            (addresses: http/https, //host, JSON and URL-encoded forms too)
//!   rp user     create LOGIN EMAIL PASSWORD [ROLE] | app-password LOGIN NAME
//!   rp cache    status | flush               the cache (memory, or Redis/Valkey/Memcached from cache_url)
//!   rp db       schema [TABLE] | optimize [--revisions N] [--dry-run] | plugin-data SLUG [--remove] | leftovers
//!   rp cgi      [--fcgi-listen ADDR]          run under a web server: FastCGI (mod_fcgid, LiteSpeed, nginx, Caddy) or CGI
//!   rp node-setup --dir DIR [--portable]       a Node.js (Express) app that runs `rp serve` (hosts with Node apps)
//!   rp cgi-setup --public DIR [--php]          write .htaccess and the start script for shared hosting
//!                                              (--php: through PHP, where the host doesn't run CGI)
//!   rp bench    [--posts 10000] [--comments 50000] [--requests 2000] [--concurrency 8] [--json] [--root DIR]
//!                                            benchmark a seeded throwaway site (or, with --root, an existing one, read-only)
//!   rp doctor                                what this host allows (threads, memory, local connections…)
//!   rp setup-key                             print the setup wizard's key (until the site is set up)
//!   rp cleanup  [--dry-run]                  clear stale AI workspace files, old backups, trash (runs daily by itself)
//!   rp version                               print the version
//!   rp update   [--check] [--now]            install the latest release; running servers switch over without downtime
//!                                            (--now: restart supervisor/systemd-managed sites at once, even mid agent run)
//!   rp mcp      --user ID [--abilities site,content,code,deploy]   the site's AI tools as an MCP server (stdio)
//!
//! The site folder (rp-config.toml, rp-content/) is --root, $RP_ROOT or the current folder.
//! The database is chosen in wp-config.toml (`database_url`) or $RP_DATABASE_URL:
//! SQLite (default), MySQL, MariaDB or PostgreSQL. MySQL/MariaDB use WordPress-compatible tables,
//! so an existing WordPress database works as-is.

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

extern "C" {
    fn mi_option_set(option: std::ffi::c_int, value: std::ffi::c_long);
    fn mi_option_get(option: std::ffi::c_int) -> std::ffi::c_long;
}

/// mimalloc's `mi_option_arena_eager_commit` (the same index in its v2 and v3; the allocator
/// test checks it).
const MI_ARENA_EAGER_COMMIT: std::ffi::c_int = 4;

/// Commit allocator memory as it's used, not a whole arena up front: the same speed, and peak
/// memory stays where the system allocator's is (about 75 MB instead of 175 MB in `rp bench`).
/// mimalloc reserves its first arena before `main`, so on Linux this runs from `.init_array`,
/// ahead of mimalloc's own start-up (unnumbered constructors run after numbered ones).
extern "C" fn allocator_setup() {
    // SAFETY: plain setters of mimalloc's own options, safe to call at any time.
    unsafe { mi_option_set(MI_ARENA_EAGER_COMMIT, 0) };
}

#[cfg(target_os = "linux")]
#[used]
#[link_section = ".init_array.00100"]
static ALLOCATOR_SETUP: extern "C" fn() = allocator_setup;

mod admin;
mod ai;
mod app;
mod apptokens;
mod archive;
mod assets;
#[cfg(test)]
mod audit_regress;
mod auth;
mod bench;
mod blocks;
mod brand;
mod cache;
mod cdn;
mod cgi;
mod comments;
mod config;
mod convert;
mod cron;
mod csrf;
mod db;
mod dbtools;
mod defaults;
mod demos;
mod directory;
mod directory_custom;
mod directory_publish;
mod export;
mod feed;
mod fields;
mod fingerprint;
mod frontend;
mod gitpush;
mod graphics;
mod headless;
mod hooks;
mod hostcheck;
mod housekeeping;
mod http;
mod i18n;
mod importer;
mod install;
mod login;
mod logs;
mod mail;
mod media;
mod menus;
#[cfg(test)]
mod min_tests;
mod minify;
mod nodeapp;
mod notify;
mod pagecache;
mod password;
mod patterns;
mod permalinks;
mod plugins;
mod posts;
mod privacy;
#[cfg(test)]
mod proptests;
mod publish;
mod pwa;
mod query;
mod queue;
mod readonly;
mod realtime;
mod redirects;
mod reqcache;
mod rest;
mod rewrite;
mod routes;
mod safe_mode;
mod search_replace;
mod seo;
mod server;
mod shortcodes;
mod siteicon;
mod speculation;
mod tailwind;
mod terms;
#[cfg(test)]
mod testsite;
mod theme_options;
mod themes;
mod threads;
mod throttle;
mod update;
mod users;
mod util;
mod visitor;
mod webp;
mod widgets;
mod wpdb;
mod wpmigrate;
mod wxr;

use std::path::PathBuf;

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1).cloned())
}

fn has(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

fn positional(args: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut skip = false;
    for a in args.iter().skip(1) {
        if skip {
            skip = false;
            continue;
        }
        if a.starts_with("--") {
            skip = !matches!(
                a.as_str(),
                "--no-sample"
                    | "--private"
                    | "--help"
                    | "--check"
                    | "--version"
                    | "--dry-run"
                    | "--allow-local-attachments"
                    | "--replace"
                    | "--activate"
                    | "--safe-mode"
                    | "--read-only"
                    | "--convert"
                    | "--no-attachments"
                    | "--create-users"
                    | "--json"
            );
            continue;
        }
        out.push(a.clone());
    }
    out
}

fn main() {
    allocator_setup(); // elsewhere (macOS, Windows): as early as Rust code runs
                       // A crash anywhere is written to the site log (the request still gets a 500 page).
    std::panic::set_hook(Box::new(|info| crate::logs::error("core", &format!("crash: {info}"))));
    let args: Vec<String> = std::env::args().collect();
    let pos = positional(&args);
    let cmd = pos.first().cloned().unwrap_or_else(|| "serve".into());
    if cmd == "help" || has(&args, "--help") {
        println!("{}", include_str!("main.rs").lines().take_while(|l| l.starts_with("//!")).map(|l| l.trim_start_matches("//!").trim_start_matches(' ')).collect::<Vec<_>>().join("\n"));
        return;
    }
    let root = flag(&args, "--root").or_else(|| config::env("RP_ROOT", "WP_RS_ROOT")).map(PathBuf::from).unwrap_or_else(|| std::env::current_dir().unwrap());
    // Programs started from other folders (plugins, PHP's opcache.file_cache) need full paths.
    let root = std::path::absolute(&root).unwrap_or(root);
    // These two don't touch a site (no config or database is created).
    if cmd == "version" || has(&args, "--version") {
        println!("{} {}", app::PRODUCT, app::VERSION);
        return;
    }
    // Inside an agent's sandbox, which can't see the site: no config or database here.
    #[cfg(unix)]
    if cmd == "mcp-relay" {
        if let Err(e) = ai::mcp::relay(pos.get(1).map(|s| s.as_str()).unwrap_or("")) {
            fail(&e);
        }
        return;
    }
    if cmd == "host-probe" {
        hostcheck::probe_child(pos.get(1).map(|s| s.as_str()).unwrap_or(""), pos.get(2).map(|s| s.as_str()));
        return;
    }
    if cmd == "doctor" {
        let _ = std::fs::create_dir_all(&root);
        for c in hostcheck::run(&root, true, None) {
            let mark = match c.ok {
                Some(true) => "ok  ",
                Some(false) => "FAIL",
                None => "    ",
            };
            println!("{mark} {}: {}", c.name, c.detail);
        }
        return;
    }
    if cmd == "bench" {
        // Its own throwaway site: never the one in the current folder or $RP_ROOT. Only an
        // explicit --root measures an existing site, and then read-only.
        let opts = bench::options(&args).unwrap_or_else(|e| fail(&e));
        match bench::run(&opts) {
            Ok(r) if has(&args, "--json") => println!("{}", serde_json::to_string_pretty(&r).unwrap_or_default()),
            Ok(r) => bench::print_text(&r),
            Err(e) => fail(&e),
        }
        return;
    }
    if cmd == "update" {
        update::cli(&root, has(&args, "--check"), has(&args, "--now"));
        return;
    }
    // The directory's own tools (its repository's CI): no site needed.
    if cmd == "directory" {
        match (pos.get(1).map(|s| s.as_str()), pos.get(2), pos.get(3)) {
            (Some("build"), Some(entries), Some(out)) => {
                let previous = args.iter().position(|a| a == "--previous").and_then(|i| args.get(i + 1)).and_then(|f| std::fs::read(f).ok());
                let assets = args.iter().position(|a| a == "--assets").and_then(|i| args.get(i + 1)).map(std::path::PathBuf::from);
                match directory::build_with_assets(std::path::Path::new(entries), previous.as_deref(), assets.as_deref()) {
                    Ok((list, problems)) => {
                        for p in &problems {
                            eprintln!("warning: {p}");
                        }
                        std::fs::write(out, serde_json::to_vec_pretty(&list).unwrap_or_default()).unwrap_or_else(|e| fail(&format!("{out}: {e}")));
                        println!("Wrote {out}: {} packages, {} problems.", list["packages"].as_array().map(|a| a.len()).unwrap_or(0), problems.len());
                    }
                    Err(e) => fail(&e),
                }
            }
            (Some("sign"), Some(key), Some(index)) => match directory::sign_index(std::path::Path::new(key), std::path::Path::new(index)) {
                Ok(out) => println!("Signed: {out}"),
                Err(e) => fail(&e),
            },
            // A pull request's entry files: checked like the build does, nothing written.
            (Some("check"), Some(_), _) => {
                let mut bad = 0;
                for f in &pos[2..] {
                    let r = std::fs::read_to_string(f)
                        .map_err(|e| e.to_string())
                        .and_then(|t| serde_json::from_str::<directory::Entry>(&t).map_err(|e| e.to_string()))
                        .and_then(|e| directory::entry_fits_file(&e, std::path::Path::new(f)).map(|_| e))
                        .and_then(|e| directory::package_from_release(&e, None, None));
                    match r {
                        Ok(p) => println!("ok  {f}: {} {} ({}, {})", p.name, p.version, p.access_label(), p.license),
                        Err(e) => {
                            bad += 1;
                            println!("BAD {f}: {e}");
                        }
                    }
                }
                std::process::exit(if bad > 0 { 1 } else { 0 });
            }
            _ => fail("usage: rp directory build ENTRIES_DIR OUT.json [--previous OLD.json] [--assets DIR] | sign KEY_FILE index.json | check ENTRY.json…"),
        }
        return;
    }
    // Plugin signing keys: no site needed.
    if cmd == "plugin" && matches!(pos.get(1).map(|s| s.as_str()), Some("keygen" | "sign")) {
        match (pos.get(1).map(|s| s.as_str()), pos.get(2), pos.get(3)) {
            (Some("keygen"), Some(out), _) => match plugins::signing::keygen(std::path::Path::new(out)) {
                Ok(public) => {
                    println!("Wrote the signing key to {out} (keep it private; readable by you only).");
                    println!("Public key: {public}");
                    println!("Fingerprint: {}", plugins::signing::fingerprint(&public));
                }
                Err(e) => fail(&e),
            },
            (Some("sign"), Some(keyfile), Some(target)) => {
                let key = plugins::signing::load_key(std::path::Path::new(keyfile)).unwrap_or_else(|e| fail(&e));
                match plugins::signing::sign_package(&key, std::path::Path::new(target)) {
                    Ok(list) => {
                        for (name, fp) in list {
                            println!("Signed {name} with key {fp}.");
                        }
                        if std::path::Path::new(target).is_dir() {
                            println!("Zip the folder exactly as it is now: a file added, changed or left out breaks the signature. (Or sign the zip itself.)");
                        }
                    }
                    Err(e) => fail(&e),
                }
            }
            _ => fail("usage: rp plugin keygen OUT_FILE | rp plugin sign KEY_FILE PLUGIN_DIR_OR_ZIP"),
        }
        return;
    }
    if cmd == "node-setup" && has(&args, "--portable") {
        // The downloadable Node.js app: needs no site, so it runs before one is opened.
        let dir = flag(&args, "--dir").unwrap_or_else(|| fail("usage: rp node-setup --portable --dir /path/to/app-folder"));
        match nodeapp::portable(std::path::Path::new(&dir)) {
            Ok(lines) => lines.iter().for_each(|l| println!("{l}")),
            Err(e) => fail(&e),
        }
        return;
    }
    let mut cfg = match config::Config::load_or_create(&root) {
        Ok(c) => c,
        Err(e) => fail(&e.to_string()),
    };
    if has(&args, "--read-only") {
        if cmd != "serve" {
            fail("--read-only is for `rp serve` (or set read_only = true in the config)");
        }
        cfg.read_only = true;
    }
    // Read-only mode: only commands that change nothing (the server, and exporting content).
    if cfg.read_only && !["serve", "cgi", "cgi-tick", "export-content"].contains(&cmd.as_str()) {
        fail(&format!("`rp {cmd}` can't run: the site is in read-only mode (read_only in the config, or RP_READ_ONLY)"));
    }
    // --listen, then --port (the config's address, this port), then $RP_LISTEN, then $PORT
    // (container platforms: all interfaces), then the config.
    let port_flag = flag(&args, "--port").map(|p| match p.parse::<u16>() {
        Ok(n) => format!("{}:{n}", cfg.listen.rsplit_once(':').map(|(h, _)| h).unwrap_or("127.0.0.1")),
        Err(_) => fail("--port takes a number, e.g. --port 3000"),
    });
    let listen = flag(&args, "--listen")
        .or(port_flag)
        .or_else(|| std::env::var("RP_LISTEN").ok().filter(|l| !l.is_empty()))
        .or_else(|| std::env::var("PORT").ok().filter(|p| p.parse::<u16>().is_ok()).map(|p| format!("0.0.0.0:{p}")))
        .unwrap_or_else(|| cfg.listen.clone());
    if has(&args, "--safe-mode") {
        safe_mode::enable_global();
    }
    // Under a web server (CGI/FastCGI) several processes share one cache: files unless a cache
    // server is configured. Commands on such a site use the same files, so their changes (a
    // scheduled post published by `rp cron run`) reach the cached pages too.
    let mut cgi_mode = (cmd == "cgi").then(|| cgi::detect(flag(&args, "--fcgi-listen")).unwrap_or_else(|e| fail(&e)));
    let file_cache = cfg.content_path().join("cache").join("objects");
    let cache_url = if !cfg.cache_url.is_empty() {
        cfg.cache_url.clone()
    } else if !cfg.read_only && (cgi_mode.is_some() || (cmd != "serve" && file_cache.is_dir())) {
        format!("file://{}", file_cache.display())
    } else {
        String::new()
    };
    if let Err(e) = cache::init(&cache_url, &cfg.secret_key) {
        fail(&format!("cache_url: {e}"));
    }
    let app = match app::App::new(cfg) {
        Ok(a) => a,
        Err(e) => fail(&format!("could not start: {e}")),
    };
    // Database, logs, chats and cache: owner only (shared servers have other accounts). Not in
    // read-only mode, which changes nothing on disk (not even permissions).
    if !app.read_only() {
        config::lock_down(&app.cfg);
    } else {
        eprintln!("Read-only mode: the database and content folder are not changed; sign-in and forms are off.");
    }
    // Commands that may run plugin code answer the plugins' host calls themselves.
    if ["plugin", "cron", "mcp", "import", "cgi"].contains(&cmd.as_str()) {
        server::start_local_host_api(app.clone());
    }
    match cmd.as_str() {
        "cleanup" => {
            let dry = has(&args, "--dry-run");
            let r = housekeeping::run(&app, dry);
            if r.lines.is_empty() {
                println!("Nothing to clean up.");
            }
            for l in &r.lines {
                println!("{} {l}", if dry { "would remove" } else { "removed" });
            }
            if r.bytes > 0 {
                println!("{} {}", if dry { "Would free" } else { "Freed" }, housekeeping::human(r.bytes));
            }
        }
        "cgi-setup" => {
            let public = flag(&args, "--public").unwrap_or_else(|| fail("usage: rp cgi-setup --public /path/to/public_html [--force] [--php]"));
            match cgi::setup(&app, std::path::Path::new(&public), has(&args, "--force"), has(&args, "--php")) {
                Ok(lines) => {
                    for l in lines {
                        println!("{l}");
                    }
                    println!("Next: open your site's address to finish the setup wizard. Details: HOSTING.md › Shared hosting.");
                }
                Err(e) => fail(&e),
            }
        }
        "node-setup" => {
            let dir = flag(&args, "--dir").unwrap_or_else(|| fail("usage: rp node-setup --dir /path/to/app-folder [--root SITE]"));
            match nodeapp::setup(&app, std::path::Path::new(&dir)) {
                Ok(lines) => {
                    for l in lines {
                        println!("{l}");
                    }
                    println!(
                        "Next: deploy that folder as a Node.js (Express) app (entry server.js), or run `npm install && npm start` there. Details: HOSTING.md › Shared hosting › As a Node.js app."
                    );
                }
                Err(e) => fail(&e),
            }
        }
        "setup-key" => {
            if app.is_installed() {
                println!("RustPress is set up: sign in at /rp-login.");
            } else {
                let key = admin::setup_key(&app);
                println!("RustPress setup key: {key}\nNot installed yet: open /rp-admin/install?key={key} on the site to set it up.");
            }
        }
        // Background work after a CGI response (started by `rp cgi`, detached).
        "cgi-tick" => cgi::background(&app),
        "ai-run" => {
            let id = pos.get(1).cloned().unwrap_or_else(|| fail("usage: rp ai-run CONVERSATION --user ID"));
            let user = flag(&args, "--user").and_then(|u| u.parse().ok()).unwrap_or_else(|| fail("--user ID is needed"));
            ai::set_app(&app);
            if let Err(e) = ai::agent::run_worker(&app, &id, user) {
                fail(&e);
            }
        }
        "cgi" => match cgi_mode.take() {
            Some(cgi::Mode::Cgi) => cgi::run_cgi(&app),
            Some(mode) => {
                if let Err(e) = cgi::run_fastcgi(&app, mode) {
                    fail(&e);
                }
            }
            None => unreachable!(),
        },
        "serve" => {
            // Started by a launcher (server.js): stop when it does, even if it was killed outright,
            // so a redeploy never leaves an old server holding the site.
            #[cfg(target_os = "linux")]
            if std::env::var_os("RP_EXIT_WITH_PARENT").is_some() {
                unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) };
                if unsafe { libc::getppid() } == 1 {
                    std::process::exit(0);
                }
            }
            let rt = threads::runtime(std::env::var("RP_THREADS").ok().and_then(|v| v.parse().ok()).or(app.cfg.threads));
            ai::init(&app);
            headless::register(&app);
            cron::start(app.clone());
            if let Err(e) = rt.block_on(server::serve(
                app.clone(),
                &listen,
                flag(&args, "--listen").is_some() || flag(&args, "--port").is_some() || std::env::var_os("RP_LISTEN").is_some() || std::env::var_os("PORT").is_some(),
            )) {
                fail(&format!("server error: {e}"));
            }
        }
        "install" => {
            let input = install::InstallInput {
                url: flag(&args, "--url").unwrap_or_else(|| format!("http://{listen}")),
                title: flag(&args, "--title").unwrap_or_else(|| "My Site".into()),
                admin_user: flag(&args, "--user").unwrap_or_else(|| "admin".into()),
                // Other users on the machine can see a command's arguments: prefer the
                // environment or `--password -` (read from standard input).
                admin_password: match flag(&args, "--password").as_deref() {
                    Some("-") => {
                        let mut line = String::new();
                        let _ = std::io::stdin().read_line(&mut line);
                        line.trim_end_matches(['\r', '\n']).to_string()
                    }
                    Some(p) => p.to_string(),
                    None => std::env::var("RP_ADMIN_PASSWORD")
                        .ok()
                        .filter(|p| !p.is_empty())
                        .unwrap_or_else(|| fail("a password is required (at least 8 characters): set RP_ADMIN_PASSWORD, or pass --password - and type it")),
                },
                admin_email: flag(&args, "--email").unwrap_or_else(|| "admin@example.com".into()),
                public: !has(&args, "--private"),
                sample_content: !has(&args, "--no-sample"),
            };
            match install::install(&app, &input) {
                Ok(id) => println!("Installed. Administrator #{id} “{}”. Log in at {}/rp-login", input.admin_user, input.url.trim_end_matches('/')),
                Err(e) => fail(&e),
            }
        }
        "publish" => {
            let dry = has(&args, "--dry-run");
            match publish::publish(&app, dry) {
                Ok(d) if dry => println!("Dry run: {} files, {} (nothing pushed).", d.files, util::size_format(d.bytes)),
                Ok(d) => match d.commit {
                    Some(c) => println!("Published {} files ({} sent), commit {}.", d.files, util::size_format(d.sent), &c[..7]),
                    None => println!("Up to date: nothing changed since the last publish."),
                },
                Err(e) => fail(&e),
            }
            for c in publish::preflight(&app).into_iter().filter(|c| !c.blocking) {
                println!("note: {}", c.text);
            }
        }
        "export" => {
            let out = pos.get(1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("dist"));
            let opts = export::Options { base: flag(&args, "--base").unwrap_or_default() };
            match export::export_with(&app, &out, &opts) {
                Ok(r) => {
                    println!("Exported {} files to {}", r.files.len(), out.display());
                    if r.skipped_svg > 0 {
                        println!("Left out {} uploaded SVG file(s): static hosts can't serve them sandboxed as the live site does.", r.skipped_svg);
                    }
                    if r.skipped_password > 0 {
                        println!("Left out {} password-protected post(s).", r.skipped_password);
                    }
                }
                Err(e) => fail(&e),
            }
        }
        "demo" => {
            // Build a throwaway demo site (SQLite, sample content) and export it as static HTML.
            let out = pos.get(1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("dist"));
            let demo_root = std::env::temp_dir().join(format!("rustpress-demo-{}", std::process::id()));
            let _ = std::fs::create_dir_all(&demo_root);
            let mut cfg = match config::Config::load_or_create(&demo_root) {
                Ok(c) => c,
                Err(e) => fail(&e.to_string()),
            };
            cfg.database_url = "sqlite://rp-content/database.sqlite".into();
            let demo = app::App::new(cfg).unwrap_or_else(|e| fail(&e.to_string()));
            let input = install::InstallInput {
                url: "http://localhost".into(),
                title: "RustPress".into(),
                admin_user: "admin".into(),
                admin_password: util::random_token(16),
                admin_email: "admin@example.com".into(),
                public: true,
                sample_content: true,
            };
            install::install(&demo, &input).unwrap_or_else(|e| fail(&e));
            install::demo_content(&demo).unwrap_or_else(|e| fail(&e));
            if out.exists() {
                let _ = std::fs::remove_dir_all(&out);
            }
            match export::export(&demo, &out) {
                Ok(n) => println!("Demo site exported: {n} files in {}", out.display()),
                Err(e) => fail(&e),
            }
            demo.plugins.stop_all();
            let _ = std::fs::remove_dir_all(&demo_root);
        }
        "theme" => match (pos.get(1).map(|s| s.as_str()), pos.get(2)) {
            (Some("activate"), Some(slug)) => match themes::switch(&app, slug) {
                Ok(()) => println!("Theme {slug} activated."),
                Err(e) => fail(&e),
            },
            (Some("build"), Some(slug)) => {
                let t = themes::list(&app).into_iter().find(|t| &t.slug == slug).unwrap_or_else(|| fail("no such theme"));
                match tailwind::build(&app, &t.dir) {
                    Ok(m) => println!("{m}"),
                    Err(e) => fail(&e),
                }
            }
            (Some("export"), Some(slug)) => {
                let out = pos.get(3).cloned().unwrap_or_else(|| format!("{slug}.zip"));
                match themes::package(&app, slug).and_then(|d| std::fs::write(&out, d).map_err(|e| e.to_string())) {
                    Ok(()) => println!("Exported theme {slug} to {out}"),
                    Err(e) => fail(&e),
                }
            }
            // A name instead of a file: from the directory.
            (Some("install"), Some(slug)) if !std::path::Path::new(slug).exists() && !slug.contains(['.', '/', '\\']) => match directory::install(&app, "theme", slug, has(&args, "--activate")) {
                Ok(m) => println!("{m}"),
                Err(e) => fail(&e),
            },
            (Some("install"), Some(file)) => {
                let data = std::fs::read(file).unwrap_or_else(|e| fail(&format!("{file}: {e}")));
                match themes::install_upload_opts(&app, file, &data, has(&args, "--replace"), has(&args, "--convert")) {
                    Ok(i) => {
                        println!("Theme “{}” {} as {}.", i.name, if i.replaced { "updated" } else { "installed" }, i.slug);
                        if let Some(w) = i.warning {
                            eprintln!("Warning: {w}");
                        }
                        if has(&args, "--activate") {
                            themes::switch(&app, &i.slug).unwrap_or_else(|e| fail(&e));
                            println!("Activated.");
                        }
                    }
                    Err(e) => fail(&e),
                }
            }
            _ => {
                let active = app.opt("stylesheet");
                for t in themes::list(&app) {
                    println!("{:<24} {:<8} {}", t.slug, if t.slug == active { "active" } else { "" }, t.name);
                }
            }
        },
        "cron" => match pos.get(1).map(|s| s.as_str()) {
            Some("run") => println!("Ran {} due event(s) and the due background jobs.", cgi::cron_job(&app)),
            _ => {
                for e in cron::list(&app) {
                    println!("{:<12} {:<40} {:<11} {}", cron::relative(e.timestamp), e.hook, e.schedule.as_deref().unwrap_or("once"), e.args);
                }
                let st = queue::stats(&app);
                println!("\nBackground jobs: {} waiting ({} due), {} running, {} failed, {} done in the last day.", st["pending"], st["due"], st["running"], st["failed"], st["done"]);
            }
        },
        "import" => {
            let file = pos.get(1).cloned().unwrap_or_else(|| fail("usage: rp import FILE.xml [--author LOGIN] [--no-attachments] [--create-users] [--allow-local-attachments]"));
            let f = std::fs::File::open(&file).unwrap_or_else(|e| fail(&format!("{file}: {e}")));
            let (nodes, base) = importer::parse(std::io::BufReader::new(f)).unwrap_or_else(|e| fail(&e));
            let assign = flag(&args, "--author").map(|l| app.get_user_by("login", &l).map(|u| u.id).unwrap_or_else(|| fail(&format!("no user “{l}”"))));
            let admin = rest::plugin_acting_user(&app);
            app::set_current_user(assign.unwrap_or(admin));
            let r = importer::import(
                &app,
                &nodes,
                &importer::Options {
                    assign_to: assign,
                    create_users: has(&args, "--create-users") || assign.is_none(),
                    fetch_attachments: !has(&args, "--no-attachments"),
                    allow_local: has(&args, "--allow-local-attachments"),
                    ..Default::default()
                },
            );
            println!("{}{}", r.summary(), if base.is_empty() { String::new() } else { format!(" (from {base})") });
            for n in r.notes {
                println!("  - {n}");
            }
        }
        "export-content" => {
            let out = pos.get(1).cloned().unwrap_or_else(|| "export.xml".into());
            let admin = rest::plugin_acting_user(&app);
            app::set_current_user(admin);
            // Holds drafts, private posts, emails and addresses: readable by this account only.
            config::write_private(std::path::Path::new(&out), wxr::export(&app, &flag(&args, "--content").unwrap_or_else(|| "all".into())).as_bytes()).unwrap_or_else(|e| fail(&e.to_string()));
            println!("Exported content to {out}");
        }
        "media" => match pos.get(1).map(|s| s.as_str()) {
            Some("regenerate") => {
                let (all, _) = app.query_posts(&posts::PostQuery {
                    post_type: vec!["attachment".into()],
                    status: vec!["inherit".into(), "publish".into(), "private".into()],
                    per_page: 1_000_000,
                    ..Default::default()
                });
                let images: Vec<_> = all.into_iter().filter(|p| p.mime_type.starts_with("image/")).collect();
                let mut made = 0;
                for p in &images {
                    match media::regenerate(&app, p.id) {
                        Ok(n) => made += n,
                        Err(e) => eprintln!("  #{} {}: {e}", p.id, p.title),
                    }
                }
                println!("Regenerated {made} image sizes for {} images.", images.len());
            }
            _ => fail("usage: rp media regenerate"),
        },
        "backup" => {
            // Every theme and plugin in one zip.
            let out = pos.get(1).cloned().unwrap_or_else(|| format!("rustpress-backup-{}.zip", chrono::Utc::now().format("%Y-%m-%d")));
            let pdir = app.cfg.plugins_dir();
            let mut items: Vec<(String, PathBuf)> = themes::list(&app).into_iter().map(|t| (format!("themes/{}", t.slug), t.dir)).collect();
            for p in app.plugins.discover(&app) {
                let src = if p.dir == pdir { pdir.join(format!("{}.php", p.slug)) } else { p.dir.clone() };
                items.push((format!("plugins/{}", p.slug), src));
            }
            match archive::pack(&items).and_then(|d| config::write_private(std::path::Path::new(&out), &d).map_err(|e| e.to_string())) {
                Ok(()) => println!("Backed up {} themes and plugins to {out}", items.len()),
                Err(e) => fail(&e),
            }
        }
        "cache" => match pos.get(1).map(|s| s.as_str()) {
            Some("status") | None => {
                println!("Cache: {}", cache::get().describe());
                match cache::get().ping() {
                    Ok(s) => println!("{s}"),
                    Err(e) => fail(&format!("can't reach it: {e}")),
                }
            }
            Some("flush") => {
                println!("{}", pagecache::clear_all(&app, "rp cache flush"));
            }
            _ => fail("usage: rp cache status | flush"),
        },
        "db" => match (pos.get(1).map(|s| s.as_str()), pos.get(2)) {
            (Some("schema"), t) => print!("{}", dbtools::schema_text(&app, t.map(|s| s.as_str()).unwrap_or(""))),
            (Some("optimize"), _) => {
                let dry = has(&args, "--dry-run");
                let keep = flag(&args, "--revisions").map(|n| n.parse::<usize>().unwrap_or_else(|_| fail("--revisions needs a number (revisions to keep per post)")));
                let r = dbtools::optimize(&app, keep, dry);
                if r.lines.is_empty() {
                    println!("Nothing to clean up.");
                }
                for l in r.lines {
                    println!("{}{l}", if dry { "would remove " } else { "" });
                }
            }
            (Some("plugin-data"), Some(slug)) => {
                if has(&args, "--remove") {
                    if app.plugins.is_active(slug) {
                        fail("Deactivate the plugin before removing its data.");
                    }
                    println!("Removed: {}", dbtools::remove_plugin_data(&app, slug).summary());
                } else {
                    let d = dbtools::plugin_data(&app, slug);
                    println!("{slug}: {}", d.summary());
                    for (t, n) in &d.tables {
                        println!("  table {t} ({n} rows)");
                    }
                    for o in &d.options {
                        println!("  option {o}");
                    }
                    for (k, key, n) in &d.meta {
                        println!("  {k} metadata {key} ({n})");
                    }
                }
            }
            (Some("leftovers"), _) => {
                let l = dbtools::leftovers(&app);
                let u = dbtools::unknown_tables(&app);
                if l.is_empty() && u.is_empty() {
                    println!("No leftovers.");
                }
                for (slug, d) in l {
                    println!("removed plugin {slug}: {} (rp db plugin-data {slug} --remove)", d.summary());
                }
                for (t, n) in u {
                    println!("table {t} ({n} rows) belongs to no installed plugin or the core");
                }
            }
            _ => fail("usage: rp db schema [TABLE] | optimize [--revisions N] [--dry-run] | plugin-data SLUG [--remove] | leftovers"),
        },
        "plugin" => match (pos.get(1).map(|s| s.as_str()), pos.get(2)) {
            (Some("export"), Some(slug)) => {
                let out = pos.get(3).cloned().unwrap_or_else(|| format!("{slug}.zip"));
                match app.plugins.package(&app, slug).and_then(|d| std::fs::write(&out, d).map_err(|e| e.to_string())) {
                    Ok(()) => println!("Exported plugin {slug} to {out}"),
                    Err(e) => fail(&e),
                }
            }
            // A name instead of a file: from the directory.
            (Some("install"), Some(slug)) if !std::path::Path::new(slug).exists() && !slug.contains(['.', '/', '\\']) => match directory::install(&app, "plugin", slug, has(&args, "--activate")) {
                Ok(m) => println!("{m}"),
                Err(e) => fail(&e),
            },
            (Some("install"), Some(file)) => {
                let data = std::fs::read(file).unwrap_or_else(|e| fail(&format!("{file}: {e}")));
                match app.plugins.install_upload(&app, file, &data, has(&args, "--replace")) {
                    Ok(i) => {
                        println!("Plugin “{}” {} as {}. {}.", i.name, if i.replaced { "updated" } else { "installed" }, i.slug, i.signed_label());
                        if let Some(w) = i.warning {
                            eprintln!("Warning: {w}");
                        }
                        if has(&args, "--activate") {
                            app.plugins.activate(&app, &i.slug).unwrap_or_else(|e| fail(&e));
                            println!("Activated.");
                        }
                    }
                    Err(e) => fail(&e),
                }
            }
            (Some("build"), Some(dir)) => {
                // A Rust plugin folder, or an installed plugin's slug.
                let d = if std::path::Path::new(dir).is_dir() { PathBuf::from(dir) } else { app.cfg.plugins_dir().join(dir) };
                if !ai::wasm_build::is_rust_wasm(&d) {
                    fail("Not a Rust WebAssembly plugin (needs plugin.json with \"runtime\": \"wasm\", Cargo.toml and src/lib.rs).");
                }
                match ai::wasm_build::build(&app, &d) {
                    Ok(msg) => println!("{msg}"),
                    Err(e) => fail(&e),
                }
            }
            // The owner typed it: a remote plugin is turned on too, after saying where it runs.
            (Some("activate"), Some(slug)) => match {
                if let Some((host, perms)) = plugins::remote::consent(&app, slug) {
                    println!("{slug} runs on {host}, which receives what its permissions allow ({perms}) and, for each page it works on, the address, form fields, the signed-in user and the visitor's IP and browser.");
                }
                app.plugins.activate_consented(&app, slug)
            } {
                Ok(()) => println!("Plugin {slug} activated."),
                Err(e) => fail(&e),
            },
            (Some("deactivate"), Some(slug)) => {
                app.plugins.can_deactivate(&app, slug).unwrap_or_else(|e| fail(&e));
                app.plugins.deactivate(&app, slug);
                println!("Plugin {slug} deactivated.");
            }
            _ => {
                for p in app.plugins.discover(&app) {
                    println!("{:<24} {:<8} {:<6} {}", p.slug, if p.active { "active" } else { "inactive" }, p.manifest.runtime, p.manifest.name);
                }
            }
        },
        "mcp" => {
            // MCP server over stdio for command-line agents and other MCP clients.
            let user = flag(&args, "--user").and_then(|u| u.parse().ok());
            ai::set_app(&app);
            if let Err(e) = ai::mcp::serve(&app, flag(&args, "--conversation"), user, flag(&args, "--abilities")) {
                fail(&e);
            }
        }
        "option" => match (pos.get(1).map(|s| s.as_str()), pos.get(2), pos.get(3)) {
            (Some("get"), Some(name), _) => println!("{}", app.opt(name)),
            (Some("set"), Some(name), Some(value)) => {
                app.update_option(name, value);
                println!("Updated {name}.");
                if (name == "siteurl" || name == "home") && !search_replace::pending(&app).is_empty() {
                    println!("Links in content may still use the old address: Settings › General shows how many and updates them, or run `rp search-replace OLD NEW --dry-run`.");
                }
            }
            _ => fail("usage: rp option get NAME | set NAME VALUE"),
        },
        "search-replace" => {
            let (Some(old), Some(new)) = (pos.get(1), pos.get(2)) else { fail("usage: rp search-replace OLD NEW [--dry-run]") };
            let dry = has(&args, "--dry-run");
            let url = |u: &str| u.starts_with("https://") || u.starts_with("http://");
            // Two site addresses: every form they're stored in, whole addresses only.
            let r = if url(old) && url(new) { search_replace::Replacer::addresses(&[(old.clone(), new.clone())]) } else { search_replace::Replacer::text(old, new) };
            if r.is_empty() {
                fail("OLD and NEW are the same.");
            }
            match search_replace::run(&app, &r, dry) {
                Ok(rep) => {
                    println!("{}: {}.", if dry { "Would change" } else { "Changed" }, rep.summary());
                    for s in &rep.skipped {
                        println!("left as it is (serialized data that can't be read): {s}");
                    }
                    if rep.changed_meanwhile > 0 {
                        println!("{} changed by someone else while this ran: left as they are now (run it again to include them).", rep.changed_meanwhile);
                    }
                    if !dry {
                        // That move is done (if it was the one Settings › General was offering).
                        search_replace::forget(&app, old, new);
                    }
                }
                Err(e) => fail(&e),
            }
        }
        "user" => match (pos.get(1).map(|s| s.as_str()), pos.get(2), pos.get(3), pos.get(4)) {
            // Passwords from standard input (`-`) or RP_USER_PASSWORD: arguments show in the process list.
            (Some("create"), Some(login), Some(email), Some(pass)) => {
                let pass = cli_password(pass, "RP_USER_PASSWORD");
                if let Some(e) = password::problem(&pass, &[login, email]) {
                    fail(&e);
                }
                match app.insert_user(login, email, &pass, pos.get(5).map(|s| s.as_str()).unwrap_or("subscriber"), "") {
                    Ok(id) => println!("Created user #{id}."),
                    Err(e) => fail(&e),
                }
            }
            // A new password without email (mail set to "log only" no longer logs reset links).
            (Some("password"), Some(login), Some(pass), _) => {
                let u = app.get_user_by("login", login).unwrap_or_else(|| fail(&format!("no user “{login}”")));
                let pass = cli_password(pass, "RP_USER_PASSWORD");
                if let Some(e) = password::problem(&pass, &[&u.login, &u.email]) {
                    fail(&e);
                }
                app.set_password(u.id, &pass);
                println!("Password changed for {login}; their other sessions were signed out.");
            }
            (Some("app-password"), Some(login), Some(name), _) => {
                let u = app.get_user_by("login", login).unwrap_or_else(|| fail(&format!("no user “{login}”")));
                let (_, pw) = app.create_app_password(u.id, name);
                println!("Application password “{name}” for {login}: {pw}");
                println!("Shown once. Use it with HTTP Basic auth ({login}:{pw}); revoke it under Users › Profile.");
            }
            _ => fail("usage: rp user create LOGIN EMAIL - [ROLE] | password LOGIN - | app-password LOGIN NAME   (- reads the password from standard input, env reads RP_USER_PASSWORD)"),
        },
        other => fail(&format!("unknown command “{other}”; try `rp help`")),
    }
    app.plugins.stop_all();
}

fn fail(msg: &str) -> ! {
    eprintln!("Error: {msg}");
    std::process::exit(1);
}

/// A password given on the command line as `-` (read one line from standard input) or as the
/// environment variable when the argument is `env`; anything else is taken as given (old scripts).
fn cli_password(arg: &str, env_name: &str) -> String {
    match arg {
        "-" => {
            let mut line = String::new();
            let _ = std::io::stdin().read_line(&mut line);
            line.trim_end_matches(['\r', '\n']).to_string()
        }
        "env" => std::env::var(env_name).unwrap_or_else(|_| fail(&format!("{env_name} isn't set"))),
        p => p.to_string(),
    }
}

#[cfg(test)]
mod allocator_tests {
    /// The option index still names arena eager commit: its default, 2 ("only where the system
    /// overcommits"), is that option's alone among mimalloc's first options; setting it reads back.
    #[test]
    fn arena_commit_option() {
        // SAFETY: mimalloc option getters/setters.
        unsafe {
            // On Linux the start-up function already set it; elsewhere it still has its default, 2
            // ("only where the system overcommits"), which no other early option has.
            let before = super::mi_option_get(super::MI_ARENA_EAGER_COMMIT);
            assert!(before == if cfg!(target_os = "linux") { 0 } else { 2 }, "{before}: not arena_eager_commit? check mimalloc.h");
            super::allocator_setup();
            assert_eq!(super::mi_option_get(super::MI_ARENA_EAGER_COMMIT), 0);
        }
    }
}
