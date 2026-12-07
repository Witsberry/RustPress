//! Site configuration (the Rust counterpart of wp-config.php), stored as TOML.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    /// Address the server listens on.
    #[serde(default = "default_listen")]
    pub listen: String,
    /// Where the data lives:
    ///   sqlite://rp-content/database.sqlite   (default; a file next to the site)
    ///   mysql://user:password@localhost:3306/wordpress
    ///   mariadb://user:password@localhost:3306/wordpress
    ///   postgres://user:password@localhost:5432/wordpress
    #[serde(default = "default_db")]
    pub database_url: String,
    /// The content folder: themes, plugins and uploads live here.
    #[serde(default = "default_content")]
    pub content_dir: String,
    /// Database table prefix, like `$table_prefix` in wp-config.php.
    #[serde(default = "default_prefix")]
    pub table_prefix: String,
    /// Secret used for cookies, nonces and password-reset keys (AUTH_KEY & co.).
    pub secret_key: String,
    /// Print extra diagnostics (WP_DEBUG).
    #[serde(default)]
    pub debug: bool,
    /// Turn off installing, replacing and removing plugins from the admin (DISALLOW_FILE_MODS).
    #[serde(default)]
    pub disallow_file_mods: bool,
    /// Turn off the theme and plugin file editors in the admin (DISALLOW_FILE_EDIT).
    #[serde(default)]
    pub disallow_file_edit: bool,
    /// Nobody may post raw HTML (scripts, iframes, forms): administrators' and editors' content
    /// is filtered like an author's (DISALLOW_UNFILTERED_HTML). Limits what a stolen admin or
    /// editor session can plant in the site.
    #[serde(default)]
    pub disallow_unfiltered_html: bool,
    /// Run without plugins and with the default theme (recovering from a broken plugin or theme).
    #[serde(default)]
    pub safe_mode: bool,
    /// Background job workers per server process (see Tools › Scheduled Tasks).
    #[serde(default = "default_queue_workers")]
    pub queue_workers: usize,
    /// Run scheduled tasks and jobs inside `rp serve` (every 30 seconds). Turn off on servers
    /// where a system cron job runs `rp cron run` instead.
    #[serde(default = "default_true")]
    pub background_cron: bool,
    /// Seconds a plugin call may take before it is abandoned.
    #[serde(default = "default_plugin_timeout")]
    pub plugin_timeout_secs: u64,
    /// The PHP program for PHP plugins (e.g. "/usr/bin/php"). Empty: found automatically,
    /// skipping wrapper scripts that run PHP inside a container.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub php_binary: Option<String>,
    /// Extra php.ini settings for PHP plugins, applied last (they win): `["opcache.jit=off"]`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub php_options: Vec<String>,
    /// A plugin service using more memory than this (MB) is restarted; 0 turns the watchdog off.
    #[serde(default = "default_plugin_memory")]
    pub plugin_memory_mb: u64,
    /// Server worker threads (`rp serve`); default: by CPU count, fewer when the host limits
    /// processes (shared hosting). RP_THREADS overrides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threads: Option<usize>,
    /// Proxies whose X-Forwarded-For header is believed (the visitor's address). Default: this
    /// machine, for Caddy or nginx in front. Empty: never believe the header.
    #[serde(default = "default_proxies")]
    pub trusted_proxies: Vec<String>,
    /// Lines per log file part (rp-content/logs/DATE.log, DATE.2.log…).
    #[serde(default = "default_log_lines")]
    pub log_max_lines: usize,
    /// Look for new RustPress releases twice a day (Dashboard › Updates shows them).
    #[serde(default = "yes")]
    pub check_updates: bool,
    /// Read-only ("shadow") mode: browse a copy of, or the live, WordPress database without
    /// changing it. The database connection is opened read-only, nothing is written to the content
    /// folder, sign-in and every form are off (`rp serve --read-only`, or RP_READ_ONLY=1).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_only: bool,

    /// Folder the config was loaded from; every relative path is resolved against it.
    /// Shared cache: `redis://[user:password@]host:6379/0`, `rediss://` (TLS), `valkey://`,
    /// `valkeys://`, or `memcached://host:11211`. Empty: in memory (one server).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub cache_url: String,
    #[serde(skip)]
    pub root: PathBuf,
    /// The config file didn't name a table prefix (older sites used `wp_` then).
    #[serde(skip)]
    pub prefix_from_default: bool,
}

fn default_listen() -> String {
    "127.0.0.1:8080".into()
}
fn default_db() -> String {
    "sqlite://rp-content/database.sqlite".into()
}
pub fn default_content() -> String {
    "rp-content".into()
}
/// New sites use `rp_` tables; a WordPress database keeps its own prefix (usually `wp_`).
pub const DEFAULT_PREFIX: &str = "rp_";

fn default_prefix() -> String {
    DEFAULT_PREFIX.into()
}
fn default_plugin_memory() -> u64 {
    512
}
fn default_proxies() -> Vec<String> {
    vec!["127.0.0.1".into(), "::1".into()]
}
fn default_log_lines() -> usize {
    5000
}
fn yes() -> bool {
    true
}
fn default_queue_workers() -> usize {
    2
}

fn default_true() -> bool {
    true
}

fn default_plugin_timeout() -> u64 {
    10
}

impl Config {
    /// Load `wp-config.toml` from `root`, creating it with fresh secrets when missing.
    pub fn load_or_create(root: &Path) -> anyhow_lite::Result<Config> {
        // Plugins run in their own folders, so every path handed to them must be absolute.
        std::fs::create_dir_all(root)?;
        let root_buf = real_path(root).unwrap_or_else(|_| std::env::current_dir().map(|d| d.join(root)).unwrap_or_else(|_| root.to_path_buf()));
        let root = root_buf.as_path();
        // rp-config.toml; an older wp-config.toml is still read if that is what the site has.
        let file = if !root.join("rp-config.toml").exists() && root.join("wp-config.toml").exists() { root.join("wp-config.toml") } else { root.join("rp-config.toml") };
        let mut cfg: Config = if file.exists() {
            let text = std::fs::read_to_string(&file)?;
            private_file(&file); // tighten configs written before this was done
            let named_prefix = text.lines().any(|l| l.trim_start().starts_with("table_prefix"));
            let parsed: anyhow_lite::Result<Config> = toml::from_str(&text).map_err(|e| anyhow_lite::err(format!("{}: {e}", file.display())));
            parsed.map(|mut c| {
                c.prefix_from_default = !named_prefix;
                c
            })?
        } else {
            let cfg = Config {
                listen: default_listen(),
                database_url: env("RP_DATABASE_URL", "WP_RS_DATABASE_URL").unwrap_or_else(default_db),
                content_dir: default_content(),
                table_prefix: default_prefix(),
                secret_key: crate::util::random_token(64),
                debug: false,
                disallow_file_mods: false,
                safe_mode: false,
                disallow_file_edit: false,
                disallow_unfiltered_html: false,
                plugin_timeout_secs: default_plugin_timeout(),
                queue_workers: default_queue_workers(),
                background_cron: true,
                php_binary: None,
                php_options: Vec::new(),
                check_updates: true,
                read_only: false,
                log_max_lines: default_log_lines(),
                trusted_proxies: default_proxies(),
                plugin_memory_mb: default_plugin_memory(),
                threads: None,
                cache_url: String::new(),
                root: root.to_path_buf(),
                prefix_from_default: false,
            };
            std::fs::create_dir_all(root)?;
            let text = format!("# RustPress configuration.\n{}", toml::to_string_pretty(&cfg).unwrap());
            write_private(&file, text.as_bytes())?;
            cfg
        };
        cfg.root = root.to_path_buf();
        // The environment wins, so containers can point at a database without editing files.
        if let Some(url) = env("RP_DATABASE_URL", "WP_RS_DATABASE_URL").or_else(database_url_file) {
            cfg.database_url = url;
        }
        if let Ok(url) = std::env::var("RP_CACHE_URL") {
            cfg.cache_url = url;
        }
        // Container platforms (Render, Railway, Fly.io, DigitalOcean): settings from the
        // environment, so nothing secret has to be in the image or a file.
        if let Ok(key) = std::env::var("RP_SECRET_KEY") {
            if key.len() >= 32 {
                cfg.secret_key = key;
            }
        }
        if let Ok(list) = std::env::var("RP_TRUSTED_PROXIES") {
            cfg.trusted_proxies = list.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        }
        if std::env::var("RP_READ_ONLY").is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true")) {
            cfg.read_only = true;
        }
        if let Ok(p) = std::env::var("RP_TABLE_PREFIX") {
            cfg.table_prefix = p;
            cfg.prefix_from_default = false;
        }
        Ok(cfg)
    }

    /// The config file in use (rp-config.toml, or an older wp-config.toml).
    pub fn file(&self) -> PathBuf {
        if !self.root.join("rp-config.toml").exists() && self.root.join("wp-config.toml").exists() {
            self.root.join("wp-config.toml")
        } else {
            self.root.join("rp-config.toml")
        }
    }

    /// Change top-level settings in the config file, keeping the owner's comments and layout.
    pub fn set_values(&self, values: &[(&str, &str)]) -> Result<(), String> {
        let file = self.file();
        let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        let mut lines: Vec<String> = text.lines().map(String::from).collect();
        // Top-level keys end where the first [table] starts.
        let top_end = lines.iter().position(|l| l.trim_start().starts_with('[')).unwrap_or(lines.len());
        for (key, value) in values {
            let line = format!("{key} = {}", toml::Value::String(value.to_string()));
            let found = lines[..top_end].iter().position(|l| l.split('=').next().map(|k| k.trim()) == Some(*key) && !l.trim_start().starts_with('#'));
            match found {
                Some(i) => lines[i] = line,
                None => lines.insert(top_end.min(lines.len()), line),
            }
        }
        let out = lines.join("\n") + "\n";
        toml::from_str::<Config>(&out).map_err(|e| format!("the new config would not be valid: {e}"))?;
        let tmp = file.with_extension("toml.tmp");
        let _ = std::fs::remove_file(&tmp);
        write_private(&tmp, out.as_bytes()).map_err(|e| format!("could not save {}: {e}", file.display()))?;
        std::fs::rename(&tmp, &file).map_err(|e| format!("could not save {}: {e}", file.display()))
    }

    pub fn content_path(&self) -> PathBuf {
        self.root.join(&self.content_dir)
    }
    /// URL path for the content folder: `/wp-content` while a WordPress site's own `wp-content`
    /// folder is in use (a migration, so content isn't rewritten before the files move), else
    /// `/rp-content`. Only these two are served (media.rs), and `content_dir` may be a full path,
    /// which must never end up in a URL.
    pub fn content_url_path(&self) -> &'static str {
        let name = std::path::Path::new(self.content_dir.trim_end_matches(['/', '\\'])).file_name();
        if name.is_some_and(|n| n.eq_ignore_ascii_case("wp-content")) {
            "/wp-content"
        } else {
            crate::routes::CONTENT
        }
    }
    pub fn plugins_dir(&self) -> PathBuf {
        self.content_path().join("plugins")
    }
    pub fn themes_dir(&self) -> PathBuf {
        self.content_path().join("themes")
    }
    pub fn uploads_dir(&self) -> PathBuf {
        self.content_path().join("uploads")
    }
}

/// A tiny error type so the crate needs no extra error-handling dependency.
pub mod anyhow_lite {
    #[derive(Debug)]
    pub struct Error(pub String);
    impl std::fmt::Display for Error {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(&self.0)
        }
    }
    impl std::error::Error for Error {}
    pub type Result<T> = std::result::Result<T, Error>;
    pub fn err(msg: impl Into<String>) -> Error {
        Error(msg.into())
    }
    macro_rules! from_err {
        ($($t:ty),*) => { $(impl From<$t> for Error { fn from(e: $t) -> Self { Error(e.to_string()) } })* };
    }
    from_err!(std::io::Error, rusqlite::Error, serde_json::Error, std::string::FromUtf8Error);
}

/// An environment variable by its RustPress name, falling back to the older name.
/// `canonicalize` without Windows' `\\?\` prefix (`\\?\C:\site` becomes `C:\site`,
/// `\\?\UNC\server\share` becomes `\\server\share`). PHP and other programs can't open
/// verbatim paths, and every path compared with the site's root must be spelled the same way,
/// so all of core resolves real paths through this.
pub fn real_path(p: impl AsRef<Path>) -> std::io::Result<std::path::PathBuf> {
    let real = std::fs::canonicalize(p)?;
    Ok(match real.to_str() {
        Some(s) if cfg!(windows) => std::path::PathBuf::from(plain_windows_path(s)),
        _ => real,
    })
}

fn plain_windows_path(s: &str) -> String {
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{rest}");
    }
    match s.strip_prefix(r"\\?\") {
        // A drive path (C:\…); other verbatim forms (volume GUIDs) stay as they are.
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') && rest.as_bytes()[0].is_ascii_alphabetic() => rest.to_string(),
        _ => s.to_string(),
    }
}

/// The config holds the secret key and the database password: readable by its owner only.
pub fn private_file(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// Write a file only its owner can read (created that way, so there's no moment it is open to others).
pub fn write_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(path)?.write_all(data)?;
    private_file(path);
    Ok(())
}

/// Folders holding logs, agent chats, workspaces and cached data: owner only. The SQLite
/// database and its `-wal`/`-shm` files likewise (they hold password hashes and keys), so other
/// accounts on a shared server can't read them.
pub fn lock_down(cfg: &Config) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        let c = cfg.content_path();
        for d in ["logs", "ai", "ai-workspace", "cache"] {
            let p = c.join(d);
            if p.is_dir() {
                let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o700));
            } else {
                let _ = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&p);
            }
        }
        if let Some(rel) = cfg.database_url.strip_prefix("sqlite://").or((!cfg.database_url.contains("://")).then_some(cfg.database_url.as_str())) {
            let db = if Path::new(rel).is_absolute() { PathBuf::from(rel) } else { cfg.root.join(rel) };
            for suffix in ["", "-wal", "-shm", "-journal"] {
                let f = PathBuf::from(format!("{}{suffix}", db.display()));
                if f.is_file() {
                    private_file(&f);
                }
            }
        }
    }
    #[cfg(not(unix))]
    let _ = cfg;
}

/// The default SQLite database, for the setup wizard.
pub fn default_database_url() -> String {
    default_db()
}

pub fn env(name: &str, old: &str) -> Option<String> {
    std::env::var(name).ok().or_else(|| std::env::var(old).ok()).filter(|v| !v.is_empty())
}

/// `RP_DATABASE_URL_FILE`: the database address read from a file (readable by the owner only).
/// The MCP server an agent's command-line program starts gets it this way, so the address and
/// its password are never in that program's settings or environment.
pub fn database_url_file() -> Option<String> {
    let p = std::env::var_os("RP_DATABASE_URL_FILE")?;
    std::fs::read_to_string(p).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

#[cfg(all(test, unix))]
mod private_files_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    #[test]
    fn secrets_and_database_are_owner_only() {
        let root = std::env::temp_dir().join(format!("rp-lock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("rp-content/logs")).unwrap();
        std::fs::set_permissions(root.join("rp-content/logs"), std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(root.join("site.db"), "x").unwrap();
        std::fs::write(root.join("site.db-wal"), "x").unwrap();
        std::fs::set_permissions(root.join("site.db"), std::fs::Permissions::from_mode(0o644)).unwrap();
        let mut cfg: Config = toml::from_str("secret_key = 'k'").unwrap();
        cfg.root = root.clone();
        cfg.database_url = "sqlite://site.db".into();
        lock_down(&cfg);
        let mode = |p: &str| std::fs::metadata(root.join(p)).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode("site.db"), 0o600);
        assert_eq!(mode("site.db-wal"), 0o600);
        assert_eq!(mode("rp-content/logs"), 0o700);
        assert_eq!(mode("rp-content/ai"), 0o700);
        write_private(&root.join("secret"), b"s").unwrap();
        assert_eq!(mode("secret"), 0o600);
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod real_path_tests {
    #[test]
    fn windows_verbatim_prefix_is_dropped() {
        assert_eq!(super::plain_windows_path(r"\\?\C:\rustpress\sdk\php\wp-plugin.php"), r"C:\rustpress\sdk\php\wp-plugin.php");
        assert_eq!(super::plain_windows_path(r"\\?\UNC\server\share\site"), r"\\server\share\site");
        assert_eq!(super::plain_windows_path(r"\\?\Volume{abc}\site"), r"\\?\Volume{abc}\site");
        assert_eq!(super::plain_windows_path(r"C:\site"), r"C:\site");
        assert_eq!(super::plain_windows_path("/srv/site"), "/srv/site");
    }
}
