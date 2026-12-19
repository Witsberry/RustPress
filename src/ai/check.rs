//! check_project: syntax checks and a security scan of a workspace project, for builders before
//! they propose an install, and for the Security Reviewer and QA Tester agents.

use crate::ai::workspace;
use crate::app::App;
use regex::Regex;
use std::path::Path;
use std::process::Command;

pub struct Finding {
    pub severity: &'static str,
    pub file: String,
    pub line: usize,
    pub message: String,
}

pub struct Report {
    pub findings: Vec<Finding>,
    pub files: usize,
}

impl Report {
    pub fn count(&self, sev: &str) -> usize {
        self.findings.iter().filter(|f| f.severity == sev).count()
    }
    pub fn text(&self) -> String {
        let mut out = format!("Checked {} files: {} errors, {} high, {} medium, {} low.\n", self.files, self.count("error"), self.count("high"), self.count("medium"), self.count("low"));
        // The same message at several places is listed once with every place (saves the model
        // reading one long message thirty times).
        for sev in ["error", "high", "medium", "low"] {
            let mut groups: Vec<(&str, Vec<String>)> = Vec::new();
            for f in self.findings.iter().filter(|f| f.severity == sev) {
                let at = format!("{}{}", f.file, if f.line > 0 { format!(":{}", f.line) } else { String::new() });
                match groups.iter_mut().find(|g| g.0 == f.message) {
                    Some(g) => g.1.push(at),
                    None => groups.push((&f.message, vec![at])),
                }
            }
            for (msg, places) in groups {
                let shown = if places.len() > 12 { format!("{} and {} more", places[..12].join(", "), places.len() - 12) } else { places.join(", ") };
                out.push_str(&format!("[{sev}] {shown}: {msg}\n"));
            }
        }
        if self.findings.is_empty() {
            out.push_str("No problems found.\n");
        }
        out
    }
}

/// Regex rules: (extensions, pattern, severity, message).
fn rules() -> Vec<(&'static [&'static str], &'static str, &'static str, &'static str)> {
    vec![
        (&["php"], r"\beval\s*\(", "high", "eval() runs arbitrary code; remove it."),
        (&["php"], r"\b(shell_exec|exec|system|passthru|proc_open|popen)\s*\(|`[^`]*\$", "high", "Runs shell commands; plugins must not."),
        (&["php"], r"\b(include|require)(_once)?\s*\(?\s*\$_(GET|POST|REQUEST|COOKIE)", "high", "Includes a file named by the request (remote/local file inclusion)."),
        (&["php"], r"unserialize\s*\(\s*\$_", "high", "unserialize() on request data allows object injection; use json_decode."),
        (&["php"], r"(echo|print)\s+[^;]*\$_(GET|POST|REQUEST|COOKIE|SERVER)", "high", "Prints request data without escaping (XSS); wrap in esc_html()/esc_attr()."),
        (&["php"], r"(query|get_results|get_var|get_row)\s*\(\s*['\x22][^;]*\$", "high", "SQL built from variables; use prepared statements."),
        (&["php"], r"(file_put_contents|fopen|unlink|rename|copy)\s*\([^;]*\$_(GET|POST|REQUEST)", "high", "File operation on a path from the request."),
        (&["php"], r"\$_(GET|POST|REQUEST)\[[^\]]+\]", "medium", "Uses request data; make sure it is sanitized (sanitize_text_field, absint…) and checked against a nonce."),
        (&["php"], r"\b(md5|sha1)\s*\(\s*\$(pass|password)", "medium", "Weak password hashing."),
        (&["php", "js", "py"], r"(?i)(api[_-]?key|secret|password|token)\s*[=:]\s*['\x22][A-Za-z0-9_\-]{16,}['\x22]", "high", "Hard-coded secret; store it in a setting instead."),
        (&["php", "js", "py"], r"https?://[^\s'\x22)]+", "low", "Calls or links an external address; check it is needed (network access needs the owner's consent)."),
        (&["js", "mjs"], r"\beval\s*\(|new\s+Function\s*\(", "high", "Runs strings as code; remove it."),
        (&["js", "mjs"], r"\.innerHTML\s*=|\.outerHTML\s*=|document\.write\s*\(|insertAdjacentHTML\s*\(", "medium", "Writes raw HTML in the browser (XSS risk); use textContent or escape values."),
        (&["js", "mjs"], r"child_process|\b(execSync|execFile|execFileSync|spawnSync|fork)\s*\(|\bspawn\s*\(", "high", "Runs processes; plugins must not."),
        // Common ways around the rules above (not a security boundary: the sandboxed runtimes are).
        (
            &["php"],
            r"\b(pcntl_exec|pcntl_fork|create_function)\s*\(|\$\w+\s*=\s*['\x22](sys|ex|shell|pass|proc|pop)['\x22]\s*\.|\$\w+\s*\(\s*\$_(GET|POST|REQUEST)|\b(ffi|FFI)::|(?:^|[^\w$>:])(dl|putenv)\s*\(",
            "high",
            "Calls functions by name or loads native code (a way around review); call functions directly.",
        ),
        (
            &["php", "js", "mjs", "py"],
            r"rp-config\.toml|wp-config\.php|/etc/passwd|\.\./\.\./|RP_DATABASE_URL|process\.env\b|getenv\s*\(|os\.environ",
            "high",
            "Reads the server's configuration, environment or files outside the plugin; plugins must use their own options and files.",
        ),
        (&["py"], r"__import__\s*\(|importlib\.import_module\s*\(", "high", "Imports modules by name (a way around review); import them directly."),
        (&["py"], r"\beval\s*\(|\bexec\s*\(", "high", "Runs strings as code; remove it."),
        (&["py"], r"os\.system\s*\(|shell\s*=\s*True|subprocess\.", "high", "Runs shell commands; plugins must not."),
        (&["py"], r"pickle\.loads?\s*\(|yaml\.load\s*\((?![^)]*SafeLoader)", "high", "Unsafe deserialization."),
        (
            &["html"],
            r"\{\{\s*(search_query|c\.author|c\.author_url|archive\.title|comments\.(?:reply_to|user_name))\s*\|\s*safe",
            "high",
            "Prints visitor-controlled text unescaped (XSS); drop |safe for this value.",
        ),
        // OWASP A01/A10: open redirects and server-side request forgery.
        (
            &["php"],
            r#"(?i)(header\s*\(\s*['"]location:[^;]*\$_(GET|POST|REQUEST)|wp_redirect\s*\(\s*\$_(GET|POST|REQUEST))"#,
            "high",
            "Redirects to an address from the request (open redirect); allow-list the targets or use wp_safe_redirect.",
        ),
        (
            &["php"],
            r"(?i)(curl_init|file_get_contents|fopen|wp_remote_(get|post|request)|fsockopen)\s*\([^;]*\$_(GET|POST|REQUEST|COOKIE)",
            "high",
            "Fetches an address taken from the request (SSRF): visitors could reach internal services. Allow-list hosts and schemes.",
        ),
        (&["js", "mjs"], r"fetch\s*\(\s*(req|request)\.(params|body|query)", "high", "Fetches an address taken from the request (SSRF); allow-list hosts and schemes."),
        (&["py"], r"(requests\.(get|post)|urlopen)\s*\([^)]*(request\.|args\[|form\[)", "high", "Fetches an address taken from the request (SSRF); allow-list hosts and schemes."),
        (&["py"], r"open\s*\([^)]*(request\.|args\[|form\[)", "high", "Opens a file path from the request (path traversal)."),
        // OWASP A02: weak randomness and hashing for secrets.
        (
            &["php"],
            r"(?i)(token|nonce|secret|key|password|salt)[^;]*=\s*[^;]*\b(rand|mt_rand|uniqid|md5\s*\(\s*time|lcg_value)\s*\(",
            "medium",
            "Weak randomness for a secret; use random_bytes()/bin2hex() or wp_generate_password().",
        ),
        (&["js", "mjs"], r"(?i)(token|nonce|secret|key|password|salt)[^;\n]*Math\.random\s*\(", "medium", "Math.random() is predictable; don't use it for tokens or secrets."),
        // OWASP A03/A08: XML entity expansion, dynamic code paths.
        (&["php"], r"LIBXML_NOENT|LIBXML_DTDLOAD", "high", "Loads XML with external entities enabled (XXE); drop LIBXML_NOENT/LIBXML_DTDLOAD."),
        (&["php"], r"\b(call_user_func(_array)?|\$\w+\s*\()\s*\(?\s*\$_(GET|POST|REQUEST)", "high", "Calls a function named by the request (remote code execution)."),
        (&["php"], r"preg_replace\s*\([^,]*/e['\x22]", "high", "preg_replace with /e runs code; use preg_replace_callback."),
        // OWASP A05: over-broad CORS.
        (
            &["php", "js", "mjs", "py"],
            r"(?i)access-control-allow-origin['\x22]?\s*[:,]\s*['\x22]\*",
            "medium",
            "Allows every site to read these responses (CORS *); limit it to the origins that need it, and never with credentials.",
        ),
    ]
}

/// An ES module (browser code with import/export), which a script parse would wrongly refuse.
fn is_module(text: &str) -> bool {
    text.lines().map(str::trim_start).any(|l| l.starts_with("import ") || l.starts_with("import{") || l.starts_with("export "))
}

fn which_ok(bin: &str) -> bool {
    Command::new(bin).arg("--version").output().is_ok()
}

fn lint(cmd: &str, args: &[&str], file: &Path) -> Option<String> {
    let out = Command::new(cmd).args(args).arg(file).output().ok()?;
    if out.status.success() {
        None
    } else {
        let msg = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        Some(msg.lines().filter(|l| !l.trim().is_empty() && !l.contains("Errors parsing")).take(3).collect::<Vec<_>>().join(" ").chars().take(400).collect())
    }
}

/// Memory-leak patterns (see the memory-safety skill). Plugins keep running between requests, so
/// state that only grows is a blocker there; in theme scripts it lives for one page view.
fn leaks(rel: &str, ext: &str, text: &str, kind: &str) -> Vec<Finding> {
    let mut out = Vec::new();
    let line_of = |needle: &str| text.lines().position(|l| l.contains(needle)).map(|i| i + 1).unwrap_or(0);
    let grow_sev = if kind == "plugin" { "high" } else { "medium" };
    let mut push = |sev: &'static str, line: usize, msg: String| out.push(Finding { severity: sev, file: rel.to_string(), line, message: format!("Memory leak: {msg}") });
    match ext {
        "js" | "mjs" | "cjs" => {
            if text.contains("setInterval(") && !text.contains("clearInterval(") {
                push(
                    "medium",
                    line_of("setInterval("),
                    "setInterval is never cleared. Keep the id and clearInterval it when the work or the page part goes away (one interval per service, never one per request).".into(),
                );
            }
            for obs in ["IntersectionObserver", "MutationObserver", "ResizeObserver", "PerformanceObserver"] {
                if text.contains(&format!("new {obs}")) && !text.contains(".disconnect(") {
                    push("medium", line_of(&format!("new {obs}")), format!("{obs} is never disconnected. Call observer.disconnect() (or unobserve) when done."));
                }
            }
            if text.contains("createObjectURL(") && !text.contains("revokeObjectURL(") {
                push("low", line_of("createObjectURL("), "object URLs are never revoked. Call URL.revokeObjectURL() when the URL is no longer shown.".into());
            }
            let decl = Regex::new(r"^(?:export\s+)?(?:const|let|var)\s+([A-Za-z_$][\w$]*)\s*=\s*(?:new\s+(?:Map|Set|WeakRef)\s*\(\s*\)|\[\s*\]|\{\s*\})\s*;?\s*$").unwrap();
            for (i, l) in text.lines().enumerate() {
                let Some(c) = decl.captures(l) else { continue };
                let n = regex::escape(&c[1]);
                let grows = Regex::new(&format!(r"\b{n}\s*(?:\.(?:set|add|push|unshift)\s*\(|\[[^\]]+\]\s*=[^=])")).unwrap().is_match(text);
                let trimmed = Regex::new(&format!(r"\b{n}\s*(?:\.(?:delete|clear|shift|pop|splice)\s*\(|\.(?:size|length)\s*(?:>|>=|===?)|\.length\s*=)|\bdelete\s+{n}\[")).unwrap().is_match(text);
                // Reassigning it (a reset) also bounds it; the declaration itself doesn't count.
                let reset = Regex::new(&format!(r"\b{n}\s*=[^=>]")).unwrap().find_iter(text).count() > 1;
                let shrinks = trimmed || reset;
                if grows && !shrinks {
                    push(
                        grow_sev,
                        i + 1,
                        format!("`{}` is a module-level collection that only grows. Bound it (a maximum size with eviction, e.g. drop the oldest entry) or keep the data in request scope.", &c[1]),
                    );
                }
            }
        }
        "php" => {
            let decl = Regex::new(r"static\s+\$(\w+)\s*=\s*(?:array\(\s*\)|\[\s*\])").unwrap();
            for c in decl.captures_iter(text) {
                let n = &c[1];
                let grows = Regex::new(&format!(r"\${n}\s*\[[^\]]*\]\s*=[^=>]")).unwrap().is_match(text);
                let bounded =
                    text.contains(&format!("count(${n})")) || text.contains(&format!("array_shift(${n})")) || text.contains(&format!("unset(${n}")) || text.contains(&format!("array_slice(${n}"));
                if grows && !bounded {
                    push(
                        grow_sev,
                        line_of(&format!("${n}")),
                        format!("static `${n}` keeps growing. PHP plugins stay loaded between requests, so cap it (`if (count(${n}) > 500) array_shift(${n});`) or don't keep it static."),
                    );
                }
            }
            if Regex::new(r#"\$GLOBALS\s*\[\s*['"]\w+['"]\s*\]\s*\[\s*\]\s*="#).unwrap().is_match(text) {
                push(grow_sev, line_of("$GLOBALS"), "appends to a $GLOBALS array, which survives between requests in RustPress. Keep request data local.".into());
            }
            if text.contains("fopen(") && !text.contains("fclose(") {
                push("low", line_of("fopen("), "fopen() without fclose(). Close every handle, on error paths too.".into());
            }
        }
        "py" => {
            for pat in ["lru_cache(maxsize=None)", "@cache\n", "@functools.cache\n"] {
                let needle = pat.trim_end_matches("\n");
                if (pat.ends_with("\n") && text.lines().any(|l| l.trim() == needle)) || (!pat.ends_with("\n") && text.contains(needle)) {
                    push(grow_sev, line_of(needle), format!("`{needle}` caches without a limit. Use lru_cache(maxsize=N) with a real N."));
                }
            }
            let decl = Regex::new(r"^([A-Za-z_]\w*)\s*(?::[^=]+)?=\s*(?:\[\s*\]|\{\s*\}|dict\(\)|list\(\)|set\(\))\s*$").unwrap();
            for (i, l) in text.lines().enumerate() {
                let Some(c) = decl.captures(l) else { continue };
                let n = regex::escape(&c[1]);
                let grows = Regex::new(&format!(r"\b{n}\s*(?:\.(?:append|add|extend|update|setdefault)\s*\(|\[[^\]]+\]\s*=[^=])")).unwrap().is_match(text);
                let shrinks = Regex::new(&format!(r"\b{n}\s*\.(?:pop|popitem|clear|remove|discard)\s*\(|\bdel\s+{n}\[|len\(\s*{n}\s*\)")).unwrap().is_match(text);
                if grows && !shrinks {
                    push(grow_sev, i + 1, format!("module-level `{}` only grows. Bound it or keep the data per request.", &c[1]));
                }
            }
        }
        _ => {}
    }
    out
}

pub fn check_dir(dir: &Path, kind: &str) -> Report {
    let files = workspace::walk(dir, 2000);
    let compiled: Vec<(&[&str], Regex, &str, &str)> = rules().into_iter().filter_map(|(e, p, s, m)| Regex::new(p).ok().map(|r| (e, r, s, m))).collect();
    let php = crate::plugins::process::php();
    let have_php = which_ok(&php);
    let have_node = which_ok("node");
    let mut findings = Vec::new();
    let mut env = minijinja::Environment::new();
    env.add_filter("date", |v: String, _f: String| v);
    env.add_filter("excerpt", |v: String, _n: Option<usize>| v);
    let admin_assets = if kind == "plugin" { admin_asset_files(dir, &files) } else { Vec::new() };
    for (rel, _) in &files {
        let path = dir.join(rel);
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        // A library add_library saved, unchanged: the checked official build, not the project's
        // own code (an edited copy is checked like any file).
        if crate::ai::tools::is_shipped_library(rel, &text) {
            continue;
        }
        let lines = text.lines().count();
        // Characters that reorder or hide code on screen (Trojan Source): what a reviewer reads
        // isn't what runs.
        if let Some(i) = text.lines().position(|l| l.chars().any(crate::util::hidden_char)) {
            findings.push(Finding { severity: "high", file: rel.clone(), line: i + 1, message: "Invisible or direction-changing characters (U+200B–200F, U+202A–202E, U+2066–2069, U+FEFF): code can read differently than it runs. Remove them; write text that needs them as escapes.".into() });
        }
        if lines > 400 && ["php", "js", "py", "html", "css", "rs"].contains(&ext.as_str()) {
            findings.push(Finding {
                severity: "low",
                file: rel.clone(),
                line: 0,
                message: format!("{lines} lines: split it into smaller, focused files (one concern each: `require('./lib/orders.js')`, includes, parts), and list them in AGENTS.md."),
            });
        }
        // Syntax.
        let mut syntax_line = 0;
        let syntax = match ext.as_str() {
            "php" if have_php => lint(&php, &["-l"], &path),
            "js" | "mjs" if have_node => lint("node", &["--check"], &path),
            // No Node here: the sandbox's own engine parses scripts (ES modules are left alone).
            "js" if !is_module(&text) => crate::plugins::wasm::check_js_syntax(&text).map(|(line, msg)| {
                syntax_line = line;
                msg
            }),
            "json" => serde_json::from_str::<serde_json::Value>(&text).err().map(|e| format!("Invalid JSON: {e}")),
            "html" if kind == "theme" => env.template_from_str(&text).err().map(|e| format!("Template syntax: {e}")),
            _ => None,
        };
        if let Some(msg) = syntax {
            findings.push(Finding { severity: "error", file: rel.clone(), line: syntax_line, message: msg });
        }
        // Security patterns.
        for (exts, re, sev, msg) in &compiled {
            if !exts.contains(&ext.as_str()) {
                continue;
            }
            for (i, line) in text.lines().enumerate() {
                if re.is_match(line) {
                    // Escaped or sanitized on the same line is fine.
                    if *sev == "medium" && ext == "php" && (line.contains("sanitize_") || line.contains("absint") || line.contains("esc_") || line.contains("intval")) {
                        continue;
                    }
                    findings.push(Finding { severity: sev, file: rel.clone(), line: i + 1, message: msg.to_string() });
                    break;
                }
            }
        }
        if !rel.contains("node_modules/") && !rel.contains("vendor/") {
            findings.extend(leaks(rel, &ext, &text, kind));
        }
        if kind == "theme" {
            findings.extend(entities(rel, &ext, &text));
        }
        findings.extend(ui_rules(rel, &ext, &text));
        if kind == "plugin" && is_admin_asset(rel, &admin_assets) {
            findings.extend(admin_design_rules(rel, &ext, &text));
        }
        if kind == "plugin" || kind == "theme" {
            findings.extend(query_in_loop(rel, &ext, &text));
        }
        // A filter on every link the site builds: a plugin call per link, per page.
        if ["js", "mjs", "php", "py"].contains(&ext.as_str()) {
            static LINK_FILTER: std::sync::LazyLock<Regex> =
                std::sync::LazyLock::new(|| Regex::new(r#"(addFilter|add_filter)\s*\(\s*['"](post_type_link|term_link|post_link|page_link)['"]"#).unwrap());
            if let Some(m) = LINK_FILTER.captures(&text) {
                let line = text[..m.get(0).map(|x| x.start()).unwrap_or(0)].lines().count().max(1);
                findings.push(Finding { severity: "medium", file: rel.clone(), line, message: format!("A `{}` filter runs for every link the site builds (100+ plugin calls on a shop page). To move addresses, use `rewrite: {{slug}}` on the type or taxonomy, or rp.addLinkRewrite(from, to): no call per link.", &m[2]) });
            }
        }
        // OWASP A01: every REST route needs a deliberate permission check.
        let route_calls = text.matches("register_rest_route(").count() + text.matches("registerRestRoute(").count();
        let checks = text.matches("permission_callback").count();
        if route_calls > checks {
            findings.push(Finding {
                severity: "high",
                file: rel.clone(),
                line: text.lines().position(|l| l.contains("register_rest_route(") || l.contains("registerRestRoute(")).map(|i| i + 1).unwrap_or(0),
                message: "A REST route has no permission_callback. Add one that checks a capability (or returns true deliberately for public, read-only data).".into(),
            });
        }
        if ext == "php" && kind == "plugin" && text.contains("Plugin Name:") && !text.contains("Permissions:") {
            findings.push(Finding { severity: "medium", file: rel.clone(), line: 0, message: "No Permissions header: the plugin gets full access. Declare only what it needs.".into() });
        }
    }
    if !dir.join("AGENTS.md").is_file() {
        findings.push(Finding {
            severity: "medium",
            file: "AGENTS.md".into(),
            line: 0,
            message: "Missing. Document the project for future agents and developers (see rustpress_docs topic “docs”).".into(),
        });
    }
    findings.extend(readme_findings(dir, kind));
    if kind == "theme" && crate::tailwind::input(dir).is_some() {
        if let Some(app) = crate::ai::app_ref() {
            if let Err(e) = crate::tailwind::build(&app, dir) {
                findings.push(Finding { severity: "error", file: "tailwind.css".into(), line: 0, message: e });
            }
        }
    }
    // Plugins with filters or actions should say where they run (performance: not on every page).
    if kind == "plugin" {
        let hooks_used = files.iter().any(|(rel, _)| {
            let t = std::fs::read_to_string(dir.join(rel)).unwrap_or_default();
            ["add_filter(", "add_action(", "addFilter(", "addAction("].iter().any(|h| t.contains(h))
        });
        let manifest_scope = std::fs::read_to_string(dir.join("plugin.json")).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()).is_some_and(|m| m.get("scope").is_some());
        let header_scope = files
            .iter()
            .any(|(rel, _)| rel.ends_with(".php") && std::fs::read_to_string(dir.join(rel)).is_ok_and(|t| crate::util::header_field(&t[..t.floor_char_boundary(8192)], "Load On").is_some()));
        if hooks_used && !manifest_scope && !header_scope {
            findings.push(Finding { severity: "low", file: "plugin.json".into(), line: 0, message: "The plugin's filters and actions run on every request. Declare where it is needed (\"scope\" in plugin.json, or Load On / Load On Paths headers in PHP) so other pages don't pay for it; use an empty scope only if it really applies everywhere.".into() });
        }
    }
    // Agents and MCP apps can only use what the plugin offers as AI tools (settings pages are
    // covered by the core). A plugin with features but no tools is invisible to them.
    if kind == "plugin" {
        // Source files only, each at most 1 MB, at most 8 MB in all.
        let mut all = String::new();
        for (rel, _) in files.iter().filter(|(rel, _)| !rel.contains("node_modules/") && !rel.contains("vendor/") && [".js", ".mjs", ".php", ".py", ".rs"].iter().any(|e| rel.ends_with(e))) {
            if all.len() > 8 << 20 {
                break;
            }
            if std::fs::metadata(dir.join(rel)).is_ok_and(|m| m.len() <= 1 << 20) {
                all.push_str(&std::fs::read_to_string(dir.join(rel)).unwrap_or_default());
                all.push('\n');
            }
        }
        if let Some(f) = ai_tools_missing(&all) {
            findings.push(f);
        }
        // Declared permissions without "admin": scripts and admin/login output are left out.
        let m: serde_json::Value = std::fs::read_to_string(dir.join("plugin.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        if let Some(perms) = m["permissions"].as_array() {
            let admin_ui = ["admin_enqueue_scripts", "admin_head", "admin_footer", "admin_notices", "login_enqueue_scripts", "login_head", "enqueue_block_editor_assets", "\"admin\"", "'admin'"]
                .iter()
                .any(|s| all.contains(s))
                || (["addMenuPage(", "addSubmenuPage(", "add_menu_page(", "add_submenu_page(", ".admin_page("].iter().any(|s| all.contains(s)) && all.contains("<script"));
            if admin_ui && !perms.iter().any(|p| p == "admin") {
                findings.push(Finding { severity: "high", file: "plugin.json".into(), line: 0, message: "The plugin adds scripts or output to admin, login or editor screens, but `permissions` doesn't list \"admin\": RustPress leaves that out (scripts and event handlers are removed from its admin pages). Add \"admin\" if the screens need scripts; the owner sees it at approval.".into() });
            }
        }
    }
    // A program started for every call: 10–50 ms each, on every page it hooks into.
    if kind == "plugin" {
        let m: serde_json::Value = std::fs::read_to_string(dir.join("plugin.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let rt = m["runtime"].as_str().unwrap_or("");
        let entry = m["entry"].as_str().unwrap_or("");
        let kept_running = entry.ends_with(".php") || entry.ends_with(".py");
        if dir.join("plugin.json").is_file() && matches!(rt, "stdio" | "") && (!kept_running || m.get("command").is_some()) {
            findings.push(Finding { severity: "medium", file: "plugin.json".into(), line: 0, message: "This plugin starts a new program for every call (10–50 ms each, on every page it hooks into). Use the sandboxed `js` or `wasm` runtime, a PHP or Python entry (kept running), or an `http` service; a per-call program only suits rare admin or scheduled work.".into() });
        }
    }
    // Sandboxed JavaScript plugins: the SDK and the plugin's own files (relative require), nothing
    // else. Only what the entry reaches is the sandboxed code; front-end scripts are browser code.
    let manifest: serde_json::Value = std::fs::read_to_string(dir.join("plugin.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    if kind == "plugin" && manifest["runtime"] == "js" {
        let entry = manifest["entry"].as_str().unwrap_or("plugin.js").to_string();
        let entry_text = std::fs::read_to_string(dir.join(&entry)).unwrap_or_default();
        if entry_text.is_empty() {
            findings.push(Finding { severity: "error", file: entry.clone(), line: 0, message: "The sandboxed plugin's entry file is missing or empty.".into() });
        }
        if !entry_text.contains(".run()") {
            findings.push(Finding { severity: "error", file: entry.clone(), line: 0, message: "Call wp.run() at the end of the entry file so the sandbox can hand requests to the plugin.".into() });
        }
        match crate::plugins::wasm::reachable(dir, &entry, entry_text) {
            Err(e) => findings.push(Finding { severity: "error", file: entry.clone(), line: 0, message: e }),
            Ok(reach) => {
                for (p, from, line) in reach.missing {
                    findings.push(Finding {
                        severity: "error",
                        file: from,
                        line,
                        message: format!("require('{p}'): no such file in the plugin (paths are relative to this file; .js, .json and folder/index.js are found)."),
                    });
                }
                let req = Regex::new(r#"require\(\s*['"]([^'"]+)['"]\s*\)"#).unwrap();
                for (rel, text) in reach.files.iter().filter(|(f, _)| !f.ends_with(".json")) {
                    for (i, l) in text.lines().enumerate() {
                        for c in req.captures_iter(l) {
                            let p = &c[1];
                            if !(p.starts_with("./") || p.starts_with("../") || p.ends_with("wp-plugin.js") || p == "rustpress") {
                                findings.push(Finding { severity: "error", file: rel.clone(), line: i + 1, message: format!("require('{p}') isn't available in the sandbox (runtime \"js\"): only the RustPress SDK and the plugin's own files ('./lib/x.js'). Use the SDK's host calls, or runtime \"http\" with Node for npm packages.") });
                            }
                        }
                        for api in ["fetch(", "setTimeout(", "setInterval(", "XMLHttpRequest", "import("] {
                            if l.contains(api) && !l.trim_start().starts_with("//") {
                                findings.push(Finding {
                                    severity: "error",
                                    file: rel.clone(),
                                    line: i + 1,
                                    message: format!(
                                        "`{}` isn't available in the sandbox (runtime \"js\"). Each call runs once and ends; use the SDK, options and scheduled events.",
                                        api.trim_end_matches('(')
                                    ),
                                });
                            }
                        }
                        if l.trim_start().starts_with("import ") || l.trim_start().starts_with("export ") {
                            findings.push(Finding {
                                severity: "error",
                                file: rel.clone(),
                                line: i + 1,
                                message: "ES module syntax (import/export) isn't supported in the sandbox: use require() and module.exports.".into(),
                            });
                        }
                    }
                }
                for (rel, text) in reach.files.iter().filter(|(f, _)| f.ends_with(".json")) {
                    if let Err(e) = serde_json::from_str::<serde_json::Value>(text) {
                        findings.push(Finding { severity: "error", file: rel.clone(), line: e.line(), message: format!("Invalid JSON: {e}") });
                    }
                }
            }
        }
    }
    // The file map agents navigate by: every code file of a split project listed in AGENTS.md.
    {
        let code: Vec<&String> = files
            .iter()
            .map(|(f, _)| f)
            .filter(|f| {
                [".js", ".php", ".py", ".rs", ".ts"].iter().any(|e| f.ends_with(e))
                    && !["node_modules/", "vendor/", "assets/", "target/", "dist/", "build/"].iter().any(|d| f.starts_with(d))
                    && !f.contains("/vendor/")
                    && !f.ends_with(".min.js")
            })
            .collect();
        if code.len() >= 3 {
            match std::fs::read_to_string(dir.join("AGENTS.md")) {
                Err(_) => findings.push(Finding {
                    severity: "low",
                    file: "AGENTS.md".into(),
                    line: 0,
                    message: format!(
                        "{} code files and no AGENTS.md: add a file map (each file, what it does, what it exports) so the next agent finds things without reading everything.",
                        code.len()
                    ),
                }),
                Ok(map) => {
                    let missing: Vec<&&String> = code.iter().filter(|f| !map.contains(f.as_str()) && !map.contains(f.rsplit('/').next().unwrap_or(f))).collect();
                    if !missing.is_empty() {
                        findings.push(Finding {
                            severity: "low",
                            file: "AGENTS.md".into(),
                            line: 0,
                            message: format!("The file map leaves out {}: add each with what it does.", missing.iter().take(10).map(|f| f.as_str()).collect::<Vec<_>>().join(", ")),
                        });
                    }
                }
            }
        }
    }
    if kind == "plugin" && crate::ai::wasm_build::is_rust_wasm(dir) {
        if let Some(app) = crate::ai::app_ref() {
            if let Err(e) = crate::ai::wasm_build::build(&app, dir) {
                findings.push(Finding { severity: "error", file: "src/lib.rs".into(), line: 0, message: e });
            }
        }
    }
    // A child theme (Template: in style.css) uses its parent's templates.
    let child = std::fs::read_to_string(dir.join("style.css")).is_ok_and(|css| {
        css.lines().take(40).any(|l| l.trim_start_matches([' ', '*', '\t']).to_ascii_lowercase().starts_with("template:") && !l.split_once(':').map(|x| x.1.trim()).unwrap_or("").is_empty())
    });
    if kind == "theme" && !child && !dir.join("templates/index.html").is_file() {
        findings.push(Finding { severity: "error", file: "templates/index.html".into(), line: 0, message: "Every theme needs templates/index.html.".into() });
    }
    if kind == "theme" {
        findings.extend(pattern_findings(dir));
        findings.extend(demo_findings(dir));
    }
    Report { findings, files: files.len() }
}

/// Things content an owner inserts or imports from a theme shouldn't carry: scripts, event
/// handlers, frames, outside forms, hidden links. (what, line)
fn risky_markup(text: &str) -> Option<(&'static str, usize)> {
    static RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(r#"(?i)(<script|<iframe|<object|<embed|\son[a-z]+\s*=|javascript:|<form[^>]+action\s*=\s*["']?https?:|display\s*:\s*none|visibility\s*:\s*hidden|left\s*:\s*-\d{3,}px)"#).unwrap()
    });
    let m = RE.find(text)?;
    let line = text[..m.start()].matches('\n').count() + 1;
    let what = match m.as_str().to_ascii_lowercase() {
        t if t.starts_with("<script") => "a script",
        t if t.contains("on") && t.contains('=') && !t.contains("display") && !t.starts_with('<') => "an event handler (on…=)",
        t if t.starts_with("<iframe") || t.starts_with("<object") || t.starts_with("<embed") => "an embedded frame",
        t if t.starts_with("javascript") => "a javascript: link",
        t if t.starts_with("<form") => "a form posting to another site",
        _ => "hidden content",
    };
    Some((what, line))
}

/// Demos (demos/<name>/) the Demos screen would leave out or import with gaps: no screenshot,
/// media the export names but doesn't ship, a front page, posts page or menu not in its content.
fn demo_findings(dir: &Path) -> Vec<Finding> {
    let (demos, bad) = crate::demos::list(dir, "");
    let mut out: Vec<Finding> =
        bad.into_iter().map(|(file, why)| Finding { severity: "high", file, line: 0, message: format!("The Demos screen leaves this demo out: {why} (theme-builder › Demos).") }).collect();
    for d in demos {
        let rel = format!("demos/{}", d.slug);
        let f = |severity: &'static str, message: String| Finding { severity, file: rel.clone(), line: 0, message };
        if d.screenshot.is_empty() {
            out.push(f("medium", "No screenshot.webp: take_listing_screenshot with demo.".into()));
        }
        let nodes = match std::fs::read(d.dir.join("content.xml")).map_err(|e| e.to_string()).and_then(|b| crate::importer::parse(std::io::Cursor::new(b))) {
            Ok((n, _)) => n,
            Err(e) => {
                out.push(f("high", format!("content.xml can't be read: {e}")));
                continue;
            }
        };
        let items: Vec<_> = nodes.iter().filter(|n| n.name == "item").collect();
        for it in &items {
            if let Some((what, _)) = risky_markup(&it.raw("content:encoded")) {
                out.push(f("high", format!("“{}” in content.xml has {what}: demo content becomes the owner's; plain blocks only.", it.raw("title").trim())));
            }
        }
        for (side, list) in &d.widgets {
            if let Some((what, _)) = list.iter().find_map(|w| risky_markup(w)) {
                out.push(f("high", format!("Widgets {side} in demo.json have {what}.")));
            }
        }
        if items.len() > crate::demos::MAX_ITEMS {
            out.push(f("high", format!("{} items; a demo holds at most {}.", items.len(), crate::demos::MAX_ITEMS)));
        }
        // Looked up as the importer does: media/2026/02/x.jpg (save_demo's layout), else media/x.jpg.
        let missing: Vec<String> = items
            .iter()
            .filter(|i| i.get("wp:post_type") == "attachment")
            .map(|i| {
                let u = i.get("wp:attachment_url");
                if u.is_empty() {
                    i.get("guid")
                } else {
                    u
                }
            })
            .filter(|u| !crate::demos::has_media(&d, u))
            .map(|u| crate::importer::media_key(&u))
            .collect();
        if !missing.is_empty() {
            out.push(f("medium", format!("Media named in content.xml but not in media/: {}. Run save_demo again.", missing.iter().take(10).cloned().collect::<Vec<_>>().join(", "))));
        }
        let page = |slug: &str| items.iter().any(|i| i.get("wp:post_type") == "page" && i.get("wp:post_name") == slug);
        for (what, slug) in [("front_page", &d.front_page), ("posts_page", &d.posts_page)] {
            if !slug.is_empty() && !page(slug) {
                out.push(f("high", format!("demo.json {what} “{slug}” isn't a page in content.xml.")));
            }
        }
        let menus: std::collections::HashSet<String> =
            items.iter().flat_map(|i| i.all("category").filter(|c| c.attr("domain") == "nav_menu").map(|c| c.text.trim().to_string()).collect::<Vec<_>>()).collect();
        for (loc, name) in &d.menus {
            if !menus.contains(name) {
                out.push(f("high", format!("demo.json menu “{name}” (location {loc}) has no items in content.xml.")));
            }
        }
    }
    out
}

/// Sections (patterns/*.html) the editor would leave out, and template code in them that would
/// show as text: only `{{ theme_url }}`, `{{ theme_uri }}`, `{{ site.home }}` and `{{ year }}` are filled in.
fn pattern_findings(dir: &Path) -> Vec<Finding> {
    static CODE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| Regex::new(r"\{%.*?%\}|\{\{.*?\}\}").unwrap());
    static FILLED: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| Regex::new(r"^\{\{\s*(theme_uri|theme_url|site\.home|year)\s*\}\}$").unwrap());
    let (found, skipped) = crate::patterns::read_dir(dir, "", "", "");
    let mut out: Vec<Finding> = skipped
        .into_iter()
        .map(|s| {
            let (file, why) = s.split_once(": ").unwrap_or((&s, ""));
            Finding {
                severity: "high",
                file: file.to_string(),
                line: 0,
                message: format!("The editor leaves this section out: {why}. Start the file with <!--\nTitle: …\nKeywords: …\n--> then block markup (theme-builder › Sections)."),
            }
        })
        .collect();
    for p in &found {
        let rel = format!("patterns/{}.html", p.name);
        let text = std::fs::read_to_string(dir.join(&rel)).unwrap_or_default();
        if let Some((what, line)) = risky_markup(&text) {
            out.push(Finding {
                severity: "high",
                file: rel.clone(),
                line,
                message: format!("Section has {what}: owners insert sections as their own content; plain blocks only (security-audit › Theme content)."),
            });
        }
        if let Some(i) = text.lines().position(|l| CODE.find_iter(l).any(|m| !FILLED.is_match(m.as_str()))) {
            out.push(Finding {
                severity: "medium",
                file: rel,
                line: i + 1,
                message: "Template code in a section is inserted as text: sections are plain block markup. Only {{ theme_url }}, {{ theme_uri }}, {{ site.home }} and {{ year }} are filled in.".into(),
            });
        }
    }
    if found.len() > crate::patterns::MAX_COUNT {
        out.push(Finding {
            severity: "medium",
            file: "patterns/".into(),
            line: 0,
            message: format!("More than {} sections: the editor offers only the first {}.", crate::patterns::MAX_COUNT, crate::patterns::MAX_COUNT),
        });
    }
    out
}

/// HTML entities where the template engine escapes the text again, so visitors would see
/// "&#39;" or "&amp;amp;" instead of the character: values in JSON (theme-options.json defaults,
/// data files) and string literals inside `{{ … }}` / `{% … %}`.
fn entities(rel: &str, ext: &str, text: &str) -> Vec<Finding> {
    static ENT: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| Regex::new(r"&(#[0-9]{1,7}|#[xX][0-9a-fA-F]{1,6}|[a-zA-Z][a-zA-Z0-9]{1,7});").unwrap());
    static EXPR: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| Regex::new(r"(?s)\{\{.*?\}\}|\{%.*?%\}").unwrap());
    let msg = "HTML entity in text the template escapes again: visitors see it literally (e.g. “&#39;” instead of '). Write the plain character (’ ' & — …); templates escape for you.";
    let mut out = Vec::new();
    match ext {
        "json" => {
            if let Some((i, _)) = text.lines().enumerate().find(|(_, l)| ENT.is_match(l)) {
                out.push(Finding { severity: "medium", file: rel.to_string(), line: i + 1, message: msg.into() });
            }
        }
        "html" => {
            for m in EXPR.find_iter(text) {
                if ENT.is_match(m.as_str()) {
                    let line = text[..m.start()].lines().count().max(1);
                    out.push(Finding { severity: "medium", file: rel.to_string(), line, message: msg.into() });
                    break;
                }
            }
        }
        _ => {}
    }
    out
}

/// A plugin's files that style admin screens: `assets` in plugin.json with `"where": ["admin"]`,
/// and stylesheets named in a file that hooks `admin_enqueue_scripts`.
fn admin_asset_files(dir: &Path, files: &[(String, u64)]) -> Vec<String> {
    let mut out = Vec::new();
    let manifest: serde_json::Value = std::fs::read_to_string(dir.join("plugin.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    for a in manifest["assets"].as_array().into_iter().flatten() {
        if a["where"].as_array().is_some_and(|w| w.iter().any(|x| x == "admin")) {
            if let Some(src) = a["src"].as_str() {
                out.push(src.trim_start_matches("./").to_string());
            }
        }
    }
    static CSS_NAME: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| Regex::new(r#"['"]([\w./-]+\.css)['"]"#).unwrap());
    for (rel, size) in files {
        if *size > 1 << 20 || ![".php", ".js", ".mjs", ".py"].iter().any(|e| rel.ends_with(e)) {
            continue;
        }
        let text = std::fs::read_to_string(dir.join(rel)).unwrap_or_default();
        if text.contains("admin_enqueue_scripts") {
            out.extend(CSS_NAME.captures_iter(&text).map(|c| c[1].trim_start_matches("./").to_string()));
        }
    }
    out
}

/// Admin screens' files: those above, and anything in an `admin/` folder or named `admin…`.
fn is_admin_asset(rel: &str, listed: &[String]) -> bool {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    rel.starts_with("admin/")
        || rel.contains("/admin/")
        || name.starts_with("admin")
        || listed.iter().any(|l| l == rel || rel.ends_with(&format!("/{l}")) || l.ends_with(&format!("/{name}")) || l == name)
}

/// The admin design system (bundled/sdk/DESIGN.md) in a plugin's admin CSS and inline styles:
/// tokens instead of raw colours, fonts, radii and shadows; no outside stylesheets or fonts; no
/// fixed widths a phone can't fit, no `nowrap` text. Warnings, one per rule and file.
fn admin_design_rules(rel: &str, ext: &str, text: &str) -> Vec<Finding> {
    static DECL: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| Regex::new(r"(?i)(?:^|[;{\s])([a-z-]+)\s*:\s*([^;{}]+)").unwrap());
    static STYLE_ATTR: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| Regex::new(r#"(?i)\bstyle\s*=\s*(?:"([^"]*)"|'([^']*)')"#).unwrap());
    static VAR: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| Regex::new(r"var\([^()]*(\([^()]*\))?[^()]*\)").unwrap());
    static COLOUR: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(r"(?i)#[0-9a-f]{3,8}\b|\b(rgba?|hsla?|oklch|lab)\(|\b(white|black|red|green|blue|gray|grey|orange|purple|yellow|pink|navy|teal|silver|maroon|olive|lime|aqua|fuchsia|brown|gold|indigo|violet|crimson|tomato|coral|salmon)\b").unwrap()
    });
    static WIDE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| Regex::new(r"(\d{3,})px").unwrap());
    static EXTERNAL: std::sync::LazyLock<Regex> =
        std::sync::LazyLock::new(|| Regex::new(r#"(?i)<link[^>]+href=["']?(https?:)?//|@import\s+(url\()?["']?(https?:)?//|fonts\.googleapis\.com|fonts\.bunny\.net|use\.typekit\.net"#).unwrap());
    let mut out: Vec<Finding> = Vec::new();
    let mut add = |line: usize, msg: &str| {
        if !out.iter().any(|f| f.message == msg) {
            out.push(Finding { severity: "low", file: rel.to_string(), line, message: msg.to_string() });
        }
    };
    // Declarations: a stylesheet's, or the inside of style="…" attributes in templates and code.
    let mut decls: Vec<(usize, String)> = Vec::new();
    for (i, l) in text.lines().enumerate() {
        if ext == "css" {
            if !l.trim_start().starts_with("--") {
                decls.push((i + 1, l.to_string()));
            }
        } else if ["html", "php", "js", "mjs", "py", "twig"].contains(&ext) {
            for c in STYLE_ATTR.captures_iter(l) {
                decls.push((i + 1, c.get(1).or(c.get(2)).map(|m| m.as_str()).unwrap_or("").to_string()));
            }
        }
        if EXTERNAL.is_match(l) && ["css", "html", "php", "js", "mjs", "py", "twig"].contains(&ext) {
            add(i + 1, "Admin screens load no outside stylesheets or fonts (CSS frameworks, Google Fonts): the admin's own classes and `var(--rp-…)` tokens already style them, offline and private (DESIGN.md).");
        }
    }
    for (line, d) in &decls {
        for c in DECL.captures_iter(d) {
            let prop = c[1].to_ascii_lowercase();
            if prop.starts_with("--") {
                continue;
            }
            let raw = c[2].trim();
            let val = VAR.replace_all(raw, "").to_string();
            let colour_prop = prop.contains("color") || prop.starts_with("background") || prop.starts_with("border") || prop == "outline" || prop == "fill" || prop == "stroke";
            if colour_prop && COLOUR.is_match(&val) {
                add(*line, "Raw colour in admin styles: use the tokens (var(--rp-text), --rp-text-muted, --rp-surface, --rp-border, --rp-accent, --rp-success/-warning/-error…) so it follows the user's colour scheme and dark mode (DESIGN.md).");
            }
            if prop == "font-family" && !raw.contains("var(--rp-font") && !matches!(val.trim(), "inherit" | "") {
                add(*line, "Own font in admin styles: use var(--rp-font) (or var(--rp-font-mono) for code), or inherit.");
            }
            if prop.ends_with("radius") && !raw.contains("var(--rp-radius") && !matches!(val.trim(), "0" | "50%" | "inherit") {
                add(*line, "Own corner radius in admin styles: use var(--rp-radius) (var(--rp-radius-pill) for pills, 50% for circles).");
            }
            if prop == "box-shadow" && !raw.contains("var(--rp-shadow") && !raw.contains("var(--rp-focus") && !matches!(val.trim(), "none" | "") {
                add(*line, "Own shadow in admin styles: the admin uses var(--rp-shadow), and only for popovers, menus and dialogs; boxes get a 1px border instead.");
            }
            if matches!(prop.as_str(), "width" | "min-width" | "flex-basis")
                && WIDE.captures_iter(&val).any(|w| w[1].parse::<u32>().is_ok_and(|n| n > 320))
                && !val.contains("min(")
                && !val.contains("max(")
            {
                add(*line, "Fixed width over 320px: phones can't fit it. Use max-width, %, min(100%, …) or a grid with minmax(min(20rem, 100%), 1fr).");
            }
            if prop == "white-space" && val.contains("nowrap") {
                add(*line, "white-space: nowrap on admin text squeezes or overflows on phones; let it wrap (overflow-wrap: anywhere for long names and addresses).");
            }
        }
    }
    out
}

/// Menu icons that say nothing, and controls left to the browser's default look.
fn ui_rules(rel: &str, ext: &str, text: &str) -> Vec<Finding> {
    static ICON_JS: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| Regex::new(r#"addMenuPage\([^)]*?icon\s*:\s*['"]([^'"]*)['"]"#).unwrap());
    static ICON_PHP: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| Regex::new(r#"add_menu_page\s*\((?:[^,]*,){5}\s*['"]([^'"]*)['"]"#).unwrap());
    static BARE_BUTTON: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(r#"<button(\s+(type|name|value|id|onclick|disabled|form|aria-[a-z]+|data-[a-z-]+|x-[a-z:.-]+|@[a-z.]+|:[a-z-]+)(=("[^"]*"|'[^']*'|[^\s>]+))?)*\s*>"#).unwrap()
    });
    let mut out = Vec::new();
    if ["js", "mjs", "php", "py", "rs"].contains(&ext) {
        for re in [&*ICON_JS, &*ICON_PHP] {
            for c in re.captures_iter(text) {
                let icon = c[1].to_string();
                let line = text[..c.get(0).map(|m| m.start()).unwrap_or(0)].lines().count().max(1);
                if crate::admin::icons::resolve(&icon).is_none() {
                    out.push(Finding {
                        severity: "medium",
                        file: rel.to_string(),
                        line,
                        message: format!("Menu icon “{icon}” doesn't exist, so the menu shows a generic icon. Pick a Lucide icon that says what the screen is (find_icons)."),
                    });
                } else if ["plugins", "folder", "file", "page", "post", "settings", "tools", "dashicons-admin-generic", "admin-generic", "dashicons-admin-plugins"].contains(&icon.as_str()) {
                    out.push(Finding {
                        severity: "low",
                        file: rel.to_string(),
                        line,
                        message: format!("Menu icon “{icon}” is generic or already used by a core menu. Pick a specific one (find_icons): e.g. shopping-cart, calendar-days, ticket, mail."),
                    });
                }
            }
        }
    }
    // Old WordPress admin file names: they work (redirected) but RustPress addresses have no .php.
    static OLD_ADMIN: std::sync::LazyLock<Regex> =
        std::sync::LazyLock::new(|| Regex::new(r#"['"`/](admin|edit|post-new|post|upload|edit-comments|edit-tags|users|profile|themes|plugins|options-general|tools)\.php\b"#).unwrap());
    if ["js", "mjs", "py", "rs"].contains(&ext) {
        if let Some(m) = OLD_ADMIN.find(text) {
            let line = text[..m.start()].lines().count().max(1);
            out.push(Finding { severity: "low", file: rel.to_string(), line, message: "WordPress-style admin address (…php). RustPress admin addresses have no .php: link with rp.adminUrl('page?page=<slug>') / admin_url(\"posts?post_type=<type>\"), and use parents like 'settings', 'tools', 'posts?post_type=<type>'.".into() });
        }
    }
    // Browser rules the core enforces: no service workers; admin screens open only as pages (never
    // framed); public-page code never reads admin pages for their nonces.
    if ["html", "php", "js", "mjs", "py", "rs"].contains(&ext) {
        let at = |needle: &str| text.find(needle).map(|i| text[..i].lines().count().max(1));
        if let Some(line) = at("serviceWorker.register") {
            out.push(Finding { severity: "medium", file: rel.to_string(), line, message: "Only the core's service worker is allowed (a site-wide worker could sit between the signed-in owner and the admin). Drop it: installable app and offline pages are Settings › General › App.".into() });
        }
        static ADMIN_FRAME: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| Regex::new(r#"<iframe[^>]*src=["'][^"']*(rp|wp)-admin"#).unwrap());
        if let Some(m) = ADMIN_FRAME.find(text) {
            let line = text[..m.start()].lines().count().max(1);
            out.push(Finding {
                severity: "medium",
                file: rel.to_string(),
                line,
                message: "Admin screens don't open inside frames (the core refuses them). Link to the screen, or show the content in the page itself.".into(),
            });
        }
        if let Some(line) = at("_wpnonce").filter(|_| text.contains("DOMParser") || text.contains(".match(/name=\"_wpnonce")) {
            out.push(Finding { severity: "medium", file: rel.to_string(), line, message: "Reading a nonce out of an admin page doesn't work (admin pages aren't served to other pages' scripts). Make your own: createNonce('<action>') / wp_create_nonce() into the page, checked with verifyNonce / check_ajax_referer.".into() });
        }
    }
    if ["html", "php", "js", "mjs", "py", "rs"].contains(&ext) {
        if let Some(m) = BARE_BUTTON.find(text) {
            let line = text[..m.start()].lines().count().max(1);
            out.push(Finding { severity: "medium", file: rel.to_string(), line, message: "A <button> without a class shows the browser's unstyled default. Give it the admin classes (button, button-primary) or the theme's button styles, with hover, focus-visible and disabled states.".into() });
        }
    }
    out
}

/// Database and host calls inside a loop or per-item callback: one round trip per item, on every
/// view (the N+1 problem). JavaScript and PHP; a heuristic, so it names the line and the fix.
fn query_in_loop(rel: &str, ext: &str, text: &str) -> Vec<Finding> {
    static LOOP: std::sync::LazyLock<Regex> =
        std::sync::LazyLock::new(|| Regex::new(r"\b(for|foreach|while)\s*\(|\.(map|forEach|flatMap|filter|reduce|some|every|find)\s*\(|\barray_map\s*\(").unwrap());
    static CALL: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(r"\b(getPostMeta|get_post_meta|getOption|get_option|queryPosts|get_posts|WP_Query|getTerms|get_terms|get_the_terms|wp_get_post_terms|getTermMeta|get_term_meta|getUserMeta|get_user_meta|get_userdata|getPost|get_post|rp_db_select|rp_db_get|wp_remote_get|wp_remote_post|wp_remote_request)\s*\(|\b(db|rp\.db|wp\.db)\.(select|get|count)\s*\(|\$wpdb->get_\w+\s*\(|\b(wp|rp)\.(http|rest)\s*\(").unwrap()
    });
    if !["js", "mjs", "php"].contains(&ext) {
        return Vec::new();
    }
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    for m in LOOP.find_iter(text) {
        // The loop's body: from the loop to the end of its first block, or to the end of the line.
        let start = m.end();
        let line_end = text[start..].find('\n').map(|i| start + i).unwrap_or(text.len());
        let brace = text[start..line_end].find('{').map(|i| start + i);
        let end = match brace {
            Some(b) => {
                let mut depth = 0i32;
                let mut e = text.len();
                for (i, c) in bytes.iter().enumerate().skip(b) {
                    match c {
                        b'{' => depth += 1,
                        b'}' => {
                            depth -= 1;
                            if depth == 0 {
                                e = i;
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                e
            }
            None => line_end,
        };
        let body = &text[start..end.min(start + 20_000)];
        if let Some(c) = body
            .lines()
            .filter(|l| !l.trim_start().starts_with("//") && !l.trim_start().starts_with('*') && !l.trim_start().starts_with('#'))
            .find_map(|l| CALL.find(l).map(|c| c.as_str().to_string()))
        {
            let line = text[..m.start()].lines().count().max(1);
            if out.iter().any(|f: &Finding| f.line == line) {
                continue;
            }
            out.push(Finding {
                severity: "medium",
                file: rel.to_string(),
                line,
                message: format!("`{}` runs inside a loop: one database or host call per item. Load them in one call before the loop (queryPosts with metaKeys, an `in` list, one read of the option) or cache them (data-access skill).", c.trim_end_matches('(').trim()),
            });
            if out.len() >= 8 {
                break;
            }
        }
    }
    out
}

/// A plugin with screens, content types, routes or tables of its own but no AI tool.
fn ai_tools_missing(text: &str) -> Option<Finding> {
    let features = [
        "addMenuPage(",
        "addSubmenuPage(",
        "add_menu_page(",
        "add_submenu_page(",
        "registerPostType(",
        "register_post_type(",
        "registerRestRoute(",
        "register_rest_route(",
        "db.createTable(",
        "createTable(",
        "rp_create_table(",
        "create_table(",
        ".admin_page(",
    ];
    let tools = ["registerAiTool(", "rp_register_ai_tool(", "register_ai_tool(", ".ai_tool("];
    (features.iter().any(|f| text.contains(f)) && !tools.iter().any(|t| text.contains(t))).then(|| Finding {
        severity: "medium",
        file: "plugin".into(),
        line: 0,
        message: "No AI tools: the site's agents and MCP apps can't use this plugin's features (only its addSettingsPage settings, through get_settings / propose_settings). Add a tool for each thing the owner does on its screens: list and read (risk read), create (draft), change or delete (ask). Load the ai-tools skill.".into(),
    })
}

/// A published README is the package's page on GitHub and in search engines: people look for
/// "RustPress plugin …" or "RustPress theme …", so the title or first paragraph has to say it.
fn readme_findings(dir: &Path, kind: &str) -> Vec<Finding> {
    if kind != "plugin" && kind != "theme" {
        return Vec::new();
    }
    let Some((file, text)) = ["README.md", "readme.md", "Readme.md"].iter().find_map(|f| std::fs::read_to_string(dir.join(f)).ok().map(|t| (f.to_string(), t))) else {
        return Vec::new();
    };
    // The title and the first paragraph after it.
    let mut top = String::new();
    let mut seen_text = false;
    let underline = |t: &str| !t.is_empty() && (t.chars().all(|c| c == '=') || t.len() >= 3 && t.chars().all(|c| c == '-'));
    let lines: Vec<&str> = text.lines().collect();
    for (i, l) in lines.iter().enumerate() {
        let t = l.trim();
        // A setext title (`Name` over `====`) is a title, its underline nothing.
        if underline(t) {
            continue;
        }
        let title = t.starts_with('#') || lines.get(i + 1).is_some_and(|n| underline(n.trim()));
        if t.is_empty() || title {
            if seen_text {
                break;
            }
            if t.is_empty() {
                continue;
            }
        }
        seen_text |= !title && !t.starts_with(['!', '[', '<']);
        top.push_str(t);
        top.push('\n');
    }
    // Link text only: `a [RustPress](https://…) plugin` reads "a RustPress plugin".
    let mut plain = String::new();
    let mut rest = top.as_str();
    while let Some(i) = rest.find("](") {
        plain.push_str(&rest[..i]);
        rest = rest[i + 2..].find(')').map_or("", |j| &rest[i + 2 + j + 1..]);
    }
    plain.push_str(rest);
    let plain = plain.replace(['[', '*', '_'], "").to_ascii_lowercase();
    // "RustPress plugin", or one word between ("RustPress block theme", "RustPress child theme").
    let words: Vec<&str> = plain.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let kinds = [kind, &format!("{kind}s")];
    if words.iter().enumerate().any(|(i, w)| *w == "rustpress" && (words.get(i + 1).is_some_and(|n| kinds.contains(n)) || words.get(i + 2).is_some_and(|n| kinds.contains(n)))) {
        return Vec::new();
    }
    vec![Finding {
        severity: "low",
        file,
        line: 1,
        message: format!(
            "The title or first paragraph doesn't say “RustPress {kind}”: on GitHub and in search engines that's what people type. Say it plainly once, with what it does, e.g. “# Name: a RustPress {kind} for …” and a first sentence a searcher would use, linking [RustPress](https://rustpress.witsberry.com) for readers new to it; no keyword lists."
        ),
    }]
}

pub fn check_project(app: &App, project: &str) -> Result<Report, String> {
    let dir = workspace::project_dir(app, project)?;
    if !dir.is_dir() {
        return Err("No such project.".into());
    }
    let mut report = check_dir(&dir, workspace::project_kind(&dir));
    // Installed under the same name: what the core ignored of its registrations when it last
    // started, each with the fix (a plugin bug to fix here, not a core issue to report).
    let frozen = workspace::frozen_code(&workspace::installed_private(app, project));
    if !frozen.is_empty() {
        report.findings.push(Finding { severity: "high", file: frozen[0].clone(), line: 0, message: workspace::frozen_note(&frozen) });
    }
    for problem in app.plugins.takeover_problems(app, project) {
        report.findings.push(Finding { severity: "error", file: "plugin.json".into(), line: 0, message: problem });
    }
    for what in app.plugins.ignored(project) {
        report.findings.push(Finding { severity: "error", file: "(installed plugin)".into(), line: 0, message: format!("ignored when it last started: {what}") });
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    #[test]
    fn unclosed_template_tags_are_linear() {
        let text = "{{ x ".repeat(80_000);
        let t = std::time::Instant::now();
        let _ = super::entities("templates/index.html", "html", &text);
        assert!(t.elapsed() < std::time::Duration::from_secs(2), "{:?}", t.elapsed());
    }

    #[test]
    fn ui_rules() {
        assert_eq!(super::ui_rules("a.js", "js", "wp.addMenuPage('s','S',cb,{topLevel:true, icon:'nope-nope'})").len(), 1);
        assert!(super::ui_rules("a.js", "js", "wp.addMenuPage('s','S',cb,{topLevel:true, icon:'shopping-cart'})").is_empty());
        assert_eq!(super::ui_rules("a.js", "js", "const u = 'admin.php?page=x';").len(), 1);
        assert!(super::ui_rules("a.js", "js", "rp.adminUrl('page?page=x')").is_empty());
        assert_eq!(super::ui_rules("a.php", "php", "add_menu_page( 'T', 'M', 'manage_options', 'shop', 'cb', 'dashicons-admin-generic', 56 );").len(), 1);
        assert_eq!(super::ui_rules("t.html", "html", r#"<form><button type="submit">Go</button></form>"#).len(), 1);
        assert!(super::ui_rules("t.html", "html", r#"<button type="submit" class="btn btn-primary">Go</button>"#).is_empty());
    }

    #[test]
    fn admin_design_rules() {
        let r = |rel: &str, ext: &str, t: &str| super::admin_design_rules(rel, ext, t).into_iter().map(|f| f.message).collect::<Vec<_>>();
        // Tokens, 0/50% radii, small widths and var() fallbacks pass.
        assert!(r("admin/a.css", "css", ".x{color:var(--rp-text);background:var(--rp-surface, #fff);border:1px solid var(--rp-border);border-radius:var(--rp-radius);width:240px}\n.y{border-radius:50%;font-family:var(--rp-font);box-shadow:var(--rp-shadow)}\n:root{--shop-gap:8px}").is_empty());
        let bad = r("admin/a.css", "css", ".x{color:#333}\n.y{background:rgb(0,0,0)}\n.z{font-family:Inter,sans-serif;border-radius:12px;box-shadow:0 10px 30px black}\n.w{width:640px;white-space:nowrap}\n@import url(https://fonts.googleapis.com/css?family=Inter);");
        assert_eq!(bad.len(), 7, "{bad:#?}"); // colour (once), font, radius, shadow, width, nowrap, outside font
        assert_eq!(r("admin/page.php", "php", r#"<div style="color:red;padding:8px">"#).len(), 1);
        assert_eq!(r("admin/page.html", "html", r#"<link rel="stylesheet" href="https://cdn.jsdelivr.net/npm/bootstrap.css">"#).len(), 1);
        assert!(r("admin/page.html", "html", r#"<div style="color:var(--rp-text-muted)">"#).is_empty());
        // Which files count as admin files.
        assert!(super::is_admin_asset("admin/style.css", &[]));
        assert!(super::is_admin_asset("assets/admin.css", &[]));
        assert!(super::is_admin_asset("css/screen.css", &["css/screen.css".into()]));
        assert!(!super::is_admin_asset("assets/front.css", &[]));
    }

    #[test]
    fn front_end_css_is_left_alone() {
        let d = std::env::temp_dir().join(format!("rp-admincss-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("assets")).unwrap();
        std::fs::write(d.join("plugin.json"), r#"{"name":"Shop","runtime":"js","assets":[{"handle":"a","src":"assets/screen.css","type":"style","where":["admin"]}]}"#).unwrap();
        std::fs::write(d.join("assets/screen.css"), ".shop-box{color:#c00}").unwrap();
        std::fs::write(d.join("assets/front.css"), ".shop-card{color:#c00;border-radius:12px}").unwrap();
        let rep = super::check_dir(&d, "plugin");
        let found: Vec<&str> = rep.findings.iter().filter(|f| f.message.contains("admin styles")).map(|f| f.file.as_str()).collect();
        assert_eq!(found, vec!["assets/screen.css"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn flags_link_filters() {
        let d = std::env::temp_dir().join(format!("rp-linkf-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("plugin.json"), r#"{"name":"x","runtime":"js","entry":"plugin.js"}"#).unwrap();
        std::fs::write(d.join("plugin.js"), "const rp = require('rustpress')();\nrp.addFilter('term_link', (u) => u);\nrp.run();\n").unwrap();
        let r = super::check_dir(&d, "plugin");
        assert!(r.findings.iter().any(|f| f.message.contains("term_link") && f.line == 2));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn finds_calls_in_loops() {
        let js = "for (const p of posts) {\n  const price = await wp.getPostMeta(p.id, 'price');\n}\nconst ids = posts.map((p) => p.id);\nconst x = items.map((i) => wp.getOption('a_' + i));";
        let f = super::query_in_loop("a.js", "js", js);
        assert_eq!(f.iter().map(|f| f.line).collect::<Vec<_>>(), vec![1, 5]);
        let php = "foreach ( $posts as $p ) {\n\t$price = get_post_meta( $p->ID, 'price', true );\n}\n$all = get_posts( $args );";
        assert_eq!(super::query_in_loop("a.php", "php", php).len(), 1);
        assert!(super::query_in_loop("a.js", "js", "const posts = await wp.queryPosts({}, { metaKeys: ['price'] });\nfor (const p of posts) total += p.meta.price;").is_empty());
    }

    #[test]
    fn wants_ai_tools() {
        assert!(super::ai_tools_missing("wp.registerPostType('book', {});").is_some());
        assert!(super::ai_tools_missing("wp.registerPostType('book', {}); wp.registerAiTool('list_books', {}, cb);").is_none());
        assert!(super::ai_tools_missing("wp.addShortcode('x', cb);").is_none());
    }

    #[test]
    fn flags_entities() {
        assert_eq!(super::entities("theme-options.json", "json", r#"{"default": "Men&#39;s"}"#).len(), 1);
        assert_eq!(super::entities("t.html", "html", r#"<p>Tom &amp; Jerry</p>{{ "Men&rsquo;s" }}"#).len(), 1);
        assert!(super::entities("t.html", "html", r#"<a href="?a=1&amp;b=2">x</a>{{ post.title|safe }}"#).is_empty());
    }

    /// A block left open (its closing brace inside a line comment) is reported with a line, with
    /// or without Node on the system.
    #[test]
    fn reports_js_syntax_errors() {
        let d = std::env::temp_dir().join(format!("rp-check-syntax-{}", std::process::id()));
        std::fs::create_dir_all(d.join("lib")).unwrap();
        std::fs::write(d.join("plugin.json"), r#"{"name": "X", "runtime": "js", "entry": "plugin.js"}"#).unwrap();
        std::fs::write(d.join("plugin.js"), "const wp = require('rustpress')();\nrequire('./lib/a');\nwp.run();\n").unwrap();
        std::fs::write(d.join("lib/a.js"), "function f() {\n  // done }\n  return 1;\n").unwrap();
        std::fs::write(d.join("lib/ok.mjs"), "export const x = 1;\n").unwrap();
        let r = super::check_dir(&d, "plugin");
        let _ = std::fs::remove_dir_all(&d);
        let bad: Vec<_> = r.findings.iter().filter(|f| f.severity == "error").collect();
        assert!(bad.iter().any(|f| f.file == "lib/a.js"), "{}", r.text());
        assert!(!bad.iter().any(|f| f.file == "plugin.js" || f.file == "lib/ok.mjs"), "{}", r.text());
        // Without Node, the sandbox's parser gives the line.
        let (line, msg) = crate::plugins::wasm::check_js_syntax("function f() {\n  // done }\n  return 1;\n").unwrap();
        assert!(line == 3 && msg.contains("isn't closed"), "{line} {msg}");
    }

    #[test]
    fn finds_problems() {
        let d = std::env::temp_dir().join(format!("rp-check-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("p.php"), "<?php\n/**\n * Plugin Name: X\n */\necho $_GET['q'];\neval($x);\n").unwrap();
        std::fs::write(d.join("a.js"), "el.innerHTML = location.hash;\n").unwrap();
        std::fs::write(d.join("svc.js"), "const seen = new Map();\nconst ok = new Map();\nexport function h(r) { seen.set(r.id, r); ok.set(r.id, 1); if (ok.size > 100) ok.delete(ok.keys().next().value); }\nsetInterval(tick, 1000);\n").unwrap();
        std::fs::write(
            d.join("owasp.php"),
            "<?php\nheader('Location: ' . $_GET['to']);\n$x = file_get_contents($_GET['u']);\n$token = md5(rand());\nregister_rest_route('a/v1', '/x', array('callback' => 'f'));\n",
        )
        .unwrap();
        std::fs::write(d.join("cache.php"), "<?php\nfunction c($k) { static $memo = []; $memo[$k] = time(); return $memo[$k]; }\n").unwrap();
        std::fs::write(d.join("m.py"), "from functools import lru_cache\nhits = []\n@lru_cache(maxsize=None)\ndef f(x):\n    hits.append(x)\n    return x\n").unwrap();
        let r = super::check_dir(&d, "plugin");
        let t = r.text();
        assert!(t.contains("eval()") && t.contains("XSS") && t.contains("Permissions") && t.contains("AGENTS.md"), "{t}");
        // Leaks: the unbounded map, the static PHP array, the uncapped cache and list, the timer.
        assert!(t.contains("`seen` is a module-level collection") && !t.contains("`ok` is a module-level"), "{t}");
        assert!(t.contains("open redirect") && t.contains("SSRF") && t.contains("Weak randomness") && t.contains("no permission_callback"), "{t}");
        assert!(t.contains("static `$memo`") && t.contains("lru_cache(maxsize=None)") && t.contains("module-level `hits`") && t.contains("setInterval is never cleared"), "{t}");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn child_themes_and_comment_markup() {
        let d = std::env::temp_dir().join(format!("rp-check-child-{}", std::process::id()));
        std::fs::create_dir_all(d.join("templates")).unwrap();
        std::fs::write(d.join("style.css"), "/*\nTheme Name: Dark\nTemplate: twentyrust\n*/\n").unwrap();
        std::fs::write(d.join("templates/single.html"), "{{ c.content|safe }}{{ comments.form_extra|safe }}").unwrap();
        let t = super::check_dir(&d, "theme").text();
        assert!(!t.contains("index.html") && !t.contains("XSS"), "{t}");
        std::fs::write(d.join("style.css"), "/*\nTheme Name: Solo\n*/\n").unwrap();
        std::fs::write(d.join("templates/single.html"), "{{ c.author|safe }}{{ comments.reply_to | safe }}").unwrap();
        let t = super::check_dir(&d, "theme").text();
        assert!(t.contains("templates/index.html") && t.contains("XSS"), "{t}");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn theme_demos_are_checked() {
        let d = std::env::temp_dir().join(format!("rp-check-demos-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("style.css"), "/*\nTheme Name: Kid\nTemplate: twentyrust\n*/\n").unwrap();
        crate::demos::tests::write_demo(&d, "cafe");
        crate::demos::tests::write_demo(&d, "bad");
        std::fs::remove_file(d.join("demos/cafe/screenshot.webp")).unwrap();
        let json = d.join("demos/bad/demo.json");
        std::fs::write(&json, std::fs::read_to_string(&json).unwrap().replace("\"front_page\": \"home\"", "\"front_page\": \"nope\"").replace("\"Main\"", "\"Footer\"")).unwrap();
        let xml = d.join("demos/cafe/content.xml");
        std::fs::write(&xml, std::fs::read_to_string(&xml).unwrap().replace("<p>We open soon.</p>", "<p>We open soon.</p><script>steal()</script>")).unwrap();
        std::fs::create_dir_all(d.join("demos/broken")).unwrap();
        let t = super::check_dir(&d, "theme").text();
        assert!(t.contains("demos/cafe") && t.contains("No screenshot") && t.contains("gone.png"), "{t}");
        assert!(t.contains("front_page “nope”") && t.contains("menu “Footer”"), "{t}");
        assert!(t.contains("demos/broken") && t.contains("demo.json"), "{t}");
        assert!(t.contains("“Opening day” in content.xml has a script"), "{t}");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn theme_sections_are_checked() {
        let d = std::env::temp_dir().join(format!("rp-check-patterns-{}", std::process::id()));
        std::fs::create_dir_all(d.join("patterns")).unwrap();
        std::fs::write(d.join("style.css"), "/*\nTheme Name: Kid\nTemplate: twentyrust\n*/\n").unwrap();
        std::fs::write(
            d.join("patterns/good.html"),
            "<!--\nTitle: Good\n-->\n<!-- wp:image -->\n<figure class=\"wp-block-image\"><img src=\"{{ theme_uri }}/a.png\" alt=\"\"/></figure>\n<!-- /wp:image -->",
        )
        .unwrap();
        std::fs::write(d.join("patterns/untitled.html"), "<!--\nKeywords: a\n-->\n<!-- wp:spacer /-->").unwrap();
        std::fs::write(d.join("patterns/big.html"), format!("<!--\nTitle: Big\n-->\n<p>{}</p>", "x".repeat(70 * 1024))).unwrap();
        std::fs::write(d.join("patterns/evil.html"), "<!--\nTitle: Evil\n-->\n<!-- wp:html --><a href=\"https://spam.test\" style=\"display:none\">x</a><img src=x onerror=alert(1)><!-- /wp:html -->")
            .unwrap();
        std::fs::write(d.join("patterns/code.html"), "<!--\nTitle: Code\n-->\n<!-- wp:paragraph -->\n<p>{{ site.name }}</p>\n<!-- /wp:paragraph -->").unwrap();
        let t = super::check_dir(&d, "theme").text();
        assert!(t.contains("patterns/untitled.html") && t.contains("Title") && t.contains("patterns/big.html") && t.contains("64 KB"), "{t}");
        assert!(t.contains("patterns/code.html") && t.contains("Template code"), "{t}");
        assert!(t.contains("patterns/evil.html") && t.contains("Section has"), "{t}");
        assert!(!t.contains("patterns/good.html"), "{t}");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn readme_names_rustpress_near_the_top() {
        let d = std::env::temp_dir().join(format!("rp-readme-seo-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = |t: &str| {
            std::fs::write(d.join("README.md"), t).unwrap();
            super::readme_findings(&d, "plugin").len()
        };
        assert_eq!(f("# Bookings\n\nTake table bookings.\n\n## Setup\nInstall this RustPress plugin."), 1, "only further down");
        assert_eq!(f("# Bookings: a RustPress plugin for restaurants\n\nTake table bookings."), 0);
        assert_eq!(f("# Bookings\n\n![shot](screenshot.webp)\n\nA RustPress plugin that takes table bookings."), 0);
        assert_eq!(f("# Bookings\n\nA [RustPress](https://rustpress.witsberry.com) **plugin** for restaurants."), 0, "linked");
        assert_eq!(f("Bookings\n========\n\nA RustPress plugin that takes bookings."), 0, "setext title");
        assert_eq!(super::readme_findings(&d, "theme").len(), 1, "a theme says theme");
        std::fs::write(d.join("README.md"), "# Tide\n\nA RustPress block theme for cafés.").unwrap();
        assert_eq!(super::readme_findings(&d, "theme").len(), 0, "one word between");
        std::fs::remove_file(d.join("README.md")).unwrap();
        assert_eq!(super::readme_findings(&d, "plugin").len(), 0, "no README: nothing to check here");
        let _ = std::fs::remove_dir_all(&d);
    }
}
