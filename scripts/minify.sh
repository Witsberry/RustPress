#!/bin/sh
# Minify the admin's scripts and styles into src/min/, which the binary embeds.
# Run after changing any of the sources below: `npm run minify` (needs Node.js).
# `cargo test` fails while a minified copy is older than its source.
# Each output starts with "/*! rp-min <first 16 hex of the source's sha256> */".
set -eu
cd "$(dirname "$0")/.."
TERSER="npx --yes terser@5.51.4"
LCSS="npx --yes lightningcss-cli@1.33.0"
out=src/min
mkdir -p "$out"
sha() { if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi; }
stamp() { printf '/*! rp-min %s */\n' "$(sha "$1" | cut -c1-16)"; }
js() {
  # Safe settings: top-level names kept (pages call them from HTML), function and class names
  # kept, no unsafe transforms.
  tmp=$(mktemp -d)/out.js
  $TERSER "$1" --ecma 2020 --compress passes=2 --mangle --keep-fnames --keep-classnames --comments false -o "$tmp"
  node --check "$tmp"
  { stamp "$1"; cat "$tmp"; } > "$out/$2"
  rm -rf "$(dirname "$tmp")"
}
css() {
  tmp=$(mktemp)
  $LCSS --minify "$1" -o "$tmp"
  { stamp "$1"; cat "$tmp"; } > "$out/$2"
  rm -f "$tmp"
}
js src/admin/admin.js admin.js
js src/admin/block-editor.js block-editor.js
js src/admin/file-editor.js file-editor.js
js src/realtime-client.js realtime-client.js
css src/admin/admin.css admin.css
css src/admin/file-editor.css file-editor.css
css src/convert/core-blocks.css core-blocks.css
ls -l "$out"
