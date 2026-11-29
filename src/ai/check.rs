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
        for sev in ["error", "high", "medium", "low"] {
            for f in self.findings.iter().filter(|f| f.severity == sev) {
                out.push_str(&format!("[{sev}] {}{}: {}\n", f.file, if f.line > 0 { format!(":{}", f.line) } else { String::new() }, f.message));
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
        (&["js", "mjs"], r"require\(\s*['\x22]child_process['\x22]\)|\bexecSync\s*\(|\bspawn\s*\(", "high", "Runs processes; plugins must not."),
        (&["py"], r"\beval\s*\(|\bexec\s*\(", "high", "Runs strings as code; remove it."),
        (&["py"], r"os\.system\s*\(|shell\s*=\s*True|subprocess\.", "high", "Runs shell commands; plugins must not."),
        (&["py"], r"pickle\.loads?\s*\(|yaml\.load\s*\((?![^)]*SafeLoader)", "high", "Unsafe deserialization."),
        (&["html"], r"\{\{\s*(search_query|c\.author|c\.content|archive\.title|comments\.[a-z_]+)\s*\|\s*safe", "high", "Prints visitor-controlled text unescaped (XSS); drop |safe for this value."),
    ]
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
    for (rel, _) in &files {
        let path = dir.join(rel);
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        let lines = text.lines().count();
        if lines > 400 && ["php", "js", "py", "html", "css", "rs"].contains(&ext.as_str()) {
            findings.push(Finding { severity: "low", file: rel.clone(), line: 0, message: format!("{lines} lines: split it into smaller, focused files (modules, includes, parts).") });
        }
        // Syntax.
        let syntax = match ext.as_str() {
            "php" if have_php => lint(&php, &["-l"], &path),
            "js" | "mjs" if have_node => lint("node", &["--check"], &path),
            "json" => serde_json::from_str::<serde_json::Value>(&text).err().map(|e| format!("Invalid JSON: {e}")),
            "html" if kind == "theme" => env.template_from_str(&text).err().map(|e| format!("Template syntax: {e}")),
            _ => None,
        };
        if let Some(msg) = syntax {
            findings.push(Finding { severity: "error", file: rel.clone(), line: 0, message: msg });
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
        if ext == "php" && kind == "plugin" && text.contains("Plugin Name:") && !text.contains("Permissions:") {
            findings.push(Finding { severity: "medium", file: rel.clone(), line: 0, message: "No Permissions header: the plugin gets full access. Declare only what it needs.".into() });
        }
    }
    if !dir.join("AGENTS.md").is_file() {
        findings.push(Finding { severity: "medium", file: "AGENTS.md".into(), line: 0, message: "Missing. Document the project for future agents and developers (see rustpress_docs topic “docs”).".into() });
    }
    if kind == "theme" && crate::tailwind::input(dir).is_some() {
        if let Some(app) = crate::ai::app_ref() {
            if let Err(e) = crate::tailwind::build(&app, dir) {
                findings.push(Finding { severity: "error", file: "tailwind.css".into(), line: 0, message: e });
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
    if kind == "theme" && !dir.join("templates/index.html").is_file() {
        findings.push(Finding { severity: "error", file: "templates/index.html".into(), line: 0, message: "Every theme needs templates/index.html.".into() });
    }
    Report { findings, files: files.len() }
}

pub fn check_project(app: &App, project: &str) -> Result<Report, String> {
    let dir = workspace::project_dir(app, project)?;
    if !dir.is_dir() {
        return Err("No such project.".into());
    }
    Ok(check_dir(&dir, workspace::project_kind(&dir)))
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_problems() {
        let d = std::env::temp_dir().join(format!("rp-check-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("p.php"), "<?php\n/**\n * Plugin Name: X\n */\necho $_GET['q'];\neval($x);\n").unwrap();
        std::fs::write(d.join("a.js"), "el.innerHTML = location.hash;\n").unwrap();
        let r = super::check_dir(&d, "plugin");
        let t = r.text();
        assert!(t.contains("eval()") && t.contains("XSS") && t.contains("Permissions") && t.contains("AGENTS.md"), "{t}");
        let _ = std::fs::remove_dir_all(d);
    }
}
