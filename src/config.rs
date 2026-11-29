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
    /// Run without plugins and with the default theme (recovering from a broken plugin or theme).
    #[serde(default)]
    pub safe_mode: bool,
    /// Seconds a plugin call may take before it is abandoned.
    #[serde(default = "default_plugin_timeout")]
    pub plugin_timeout_secs: u64,
    /// The PHP program for PHP plugins (e.g. "/usr/bin/php"). Empty: found automatically,
    /// skipping wrapper scripts that run PHP inside a container.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub php_binary: Option<String>,

    /// Folder the config was loaded from; every relative path is resolved against it.
    #[serde(skip)]
    pub root: PathBuf,
}

fn default_listen() -> String {
    "127.0.0.1:8080".into()
}
fn default_db() -> String {
    "sqlite://rp-content/database.sqlite".into()
}
fn default_content() -> String {
    "rp-content".into()
}
fn default_prefix() -> String {
    "wp_".into()
}
fn default_plugin_timeout() -> u64 {
    10
}

impl Config {
    /// Load `wp-config.toml` from `root`, creating it with fresh secrets when missing.
    pub fn load_or_create(root: &Path) -> anyhow_lite::Result<Config> {
        // Plugins run in their own folders, so every path handed to them must be absolute.
        std::fs::create_dir_all(root)?;
        let root_buf = std::fs::canonicalize(root).unwrap_or_else(|_| std::env::current_dir().map(|d| d.join(root)).unwrap_or_else(|_| root.to_path_buf()));
        let root = root_buf.as_path();
        // rp-config.toml; an older wp-config.toml is still read if that is what the site has.
        let file = if !root.join("rp-config.toml").exists() && root.join("wp-config.toml").exists() { root.join("wp-config.toml") } else { root.join("rp-config.toml") };
        let mut cfg: Config = if file.exists() {
            let text = std::fs::read_to_string(&file)?;
            toml::from_str(&text).map_err(|e| anyhow_lite::err(format!("{}: {e}", file.display())))?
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
                plugin_timeout_secs: default_plugin_timeout(),
                php_binary: None,
                root: root.to_path_buf(),
            };
            std::fs::create_dir_all(root)?;
            let text = format!(
                "# RustPress configuration.\n{}",
                toml::to_string_pretty(&cfg).unwrap()
            );
            std::fs::write(&file, text)?;
            cfg
        };
        cfg.root = root.to_path_buf();
        // The environment wins, so containers can point at a database without editing files.
        if let Some(url) = env("RP_DATABASE_URL", "WP_RS_DATABASE_URL") {
            cfg.database_url = url;
        }
        Ok(cfg)
    }

    pub fn content_path(&self) -> PathBuf {
        self.root.join(&self.content_dir)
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
pub fn env(name: &str, old: &str) -> Option<String> {
    std::env::var(name).ok().or_else(|| std::env::var(old).ok()).filter(|v| !v.is_empty())
}
