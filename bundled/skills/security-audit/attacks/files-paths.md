# Files, paths, uploads (CWE-22, 59, 73, 434, 409, 552)
Look for
- Paths built from input: `..`, absolute paths, `\`, URL-encoded `%2e%2e`, null bytes; symlinks inside folders the plugin writes.
- Uploads: extension allow-list (not just MIME), double extensions (`a.php.jpg`), SVG/HTML stored where they are served, size limits, image bombs.
- Archives: zip entries with `..` or absolute names (zip slip), huge expansion ratios.
- Private files (invoices, exports, paid downloads) in the public media library or served by a path from the request.
- Files written to the plugin folder at run time; deletes driven by input.
Core defends: uploads served with nosniff and a sandbox CSP; code and config files never served; sandboxed JS has no file access; private files (`rp_file_put`, `rp.files.put`) served only through a checked `{file: …}` answer.
Prove: call_route or the upload form with `../../rp-config.toml`, `%2e%2e%2f`, `a.php`, `a.svg`, a zip containing `../x`; request another user's private file id.
Severity: write or execute outside the folder: critical; read config or other users' files: high.
