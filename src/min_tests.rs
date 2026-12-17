//! The admin's scripts and styles ship minified (src/min/, made by scripts/minify.sh). These
//! tests fail while a minified copy is older than its source, and run the scripts' own tests
//! (block editor model, file editor formatters) against the minified copies too.

/// (source, minified copy): both as the binary sees them.
const PAIRS: &[(&str, &str, &str)] = &[
    ("src/admin/admin.js", include_str!("admin/admin.js"), include_str!("min/admin.js")),
    ("src/admin/block-editor.js", include_str!("admin/block-editor.js"), include_str!("min/block-editor.js")),
    ("src/admin/file-editor.js", include_str!("admin/file-editor.js"), include_str!("min/file-editor.js")),
    ("src/realtime-client.js", include_str!("realtime-client.js"), include_str!("min/realtime-client.js")),
    ("src/admin/admin.css", include_str!("admin/admin.css"), include_str!("min/admin.css")),
    ("src/admin/file-editor.css", include_str!("admin/file-editor.css"), include_str!("min/file-editor.css")),
    ("src/convert/core-blocks.css", include_str!("convert/core-blocks.css"), include_str!("min/core-blocks.css")),
];

#[test]
fn minified_copies_match_their_sources() {
    for (name, src, min) in PAIRS {
        let want = format!("/*! rp-min {} */", &crate::util::sha256_hex(src.as_bytes())[..16]);
        assert!(min.starts_with(&want), "{name} changed: run `npm run minify` (scripts/minify.sh) and commit src/min/");
        assert!(min.len() < src.len(), "{name}: the minified copy isn't smaller");
    }
}

/// The minified scripts parse, and the block editor's model tests pass on the minified one.
#[test]
fn minified_scripts_still_work() {
    if std::process::Command::new("node").arg("--version").output().is_err() {
        return;
    }
    let root = env!("CARGO_MANIFEST_DIR");
    for (name, _, _) in PAIRS.iter().filter(|(n, _, _)| n.ends_with(".js")) {
        let min = format!("{root}/src/min/{}", name.rsplit('/').next().unwrap());
        let out = std::process::Command::new("node").arg("--check").arg(&min).output().unwrap();
        assert!(out.status.success(), "{min}: {}", String::from_utf8_lossy(&out.stderr));
    }
    // Each script's own tests, on the source and on the minified copy.
    for (test, var, min) in [("block-editor.test.js", "RP_BLOCK_EDITOR_JS", "block-editor.js"), ("file-editor.test.js", "RP_FILE_EDITOR_JS", "file-editor.js")] {
        for file in [format!("{root}/src/admin/{min}"), format!("{root}/src/min/{min}")] {
            let out = std::process::Command::new("node").arg(format!("{root}/src/admin/{test}")).env(var, &file).output().unwrap();
            assert!(out.status.success(), "{test} on {file}: {}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        }
    }
}
