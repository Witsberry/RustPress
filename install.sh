#!/bin/sh
# Install RustPress (the `rp` program) on Linux or macOS:
#
#   curl -fsSL https://raw.githubusercontent.com/Witsberry/RustPress/main/install.sh | sh
#
# It asks how you'll run RustPress:
#   1. Standard      installs `rp` for this computer into /usr/local/bin (or ~/.local/bin without
#                    root): servers, VPS, and hosting with CGI/FastCGI.
#   2. Node.js app   downloads the ready Node.js app (a zip with RustPress inside) to upload to a
#                    host with Node.js apps (Hostinger, cPanel "Setup Node.js App", Plesk).
# Either way it checks the download's SHA-256 checksum and the release signature. Nothing else is
# installed or changed.
#
# Options (environment variables):
#   RP_MODE=standard|node    skip the question
#   RP_VERSION=0.1.1         a specific version instead of the latest
#   RP_INSTALL_DIR=/opt/bin  where to put `rp` (standard)
#   RP_NODE_ARCH=x64|arm64   the host's processor for the Node.js app (default x64)
#   RP_APP_DIR=~/myapp       Node.js app: unpack it into this folder instead of saving the zip
#   RP_REPO=owner/name       another copy of the repository (forks)
set -eu

REPO="${RP_REPO:-Witsberry/RustPress}"
# The RustPress release key (Ed25519). Releases whose checksums aren't signed with it are refused.
PUBKEY="-----BEGIN PUBLIC KEY-----
MCowBQYDK2VwAyEA8c05/Aw4CL+me/43nNtUT81r5vn4bZKnVhdZzab8nYc=
-----END PUBLIC KEY-----"

say() { printf '%s\n' "$*"; }
fail() { printf 'Error: %s\n' "$*" >&2; exit 1; }
have() { command -v "$1" >/dev/null 2>&1; }

if have curl; then
  get() { curl -fsSL --proto '=https' --tlsv1.2 -o "$2" "$1"; }
  get_text() { curl -fsSL --proto '=https' --tlsv1.2 "$1"; }
elif have wget; then
  get() { wget -q -O "$2" "$1"; }
  get_text() { wget -q -O - "$1"; }
else
  fail "curl or wget is needed"
fi

mode="${RP_MODE:-}"
if [ -z "$mode" ]; then
  if [ -r /dev/tty ] && [ -w /dev/tty ] && (: </dev/tty) 2>/dev/null; then
    printf '%s\n' "How will you run RustPress?" \
      "  1) Standard     - install rp on this computer (server, VPS, CGI/FastCGI hosting)" \
      "  2) Node.js app  - a ready app to upload to a host with Node.js apps (Hostinger, cPanel, Plesk)" >/dev/tty
    printf 'Choose 1 or 2 [1]: ' >/dev/tty
    read -r answer </dev/tty || answer=""
    case "$answer" in 2 | n | N | node | Node*) mode=node ;; *) mode=standard ;; esac
  else
    mode=standard
  fi
fi
case "$mode" in
  standard | std | binary) mode=standard ;;
  node | nodejs | node-app) mode=node ;;
  *) fail "RP_MODE is standard or node" ;;
esac

case "$(uname -s)" in
  # Android (Termux) reports Linux, but needs the build linked for Android's loader.
  Linux)
    os=linux
    if [ "$(uname -o 2>/dev/null)" = Android ] || [ -n "${TERMUX_VERSION:-}" ] || [ -e /system/build.prop ]; then os=android; fi ;;
  Darwin) os=macos ;;
  *) [ "$mode" = node ] && os=other || fail "this installer is for Linux and macOS; on Windows download the .zip from https://github.com/$REPO/releases" ;;
esac
case "$(uname -m)" in
  x86_64 | amd64) arch=x64 ;;
  aarch64 | arm64) arch=arm64 ;;
  *) fail "no RustPress build for $(uname -m) yet" ;;
esac
[ "$os" = android ] && [ "$arch" != arm64 ] && [ "$mode" != node ] && fail "on Android only 64-bit ARM phones and tablets have a RustPress build"

version="${RP_VERSION:-}"
if [ -z "$version" ]; then
  version=$(get_text "https://api.github.com/repos/$REPO/releases/latest" | sed -n 's/.*"tag_name": *"v\{0,1\}\([^"]*\)".*/\1/p' | head -n 1)
  [ -n "$version" ] || fail "couldn't find the latest release of $REPO"
fi
version="${version#v}"
if [ "$mode" = node ]; then
  # The app runs on the host, not here: Linux, x64 unless told otherwise.
  arch="${RP_NODE_ARCH:-x64}"
  case "$arch" in x64 | arm64) ;; *) fail "RP_NODE_ARCH is x64 or arm64" ;; esac
  name="rustpress-$version-node-linux-$arch"; file="$name.zip"
else
  name="rustpress-$version-$os-$arch"; file="$name.tar.gz"
fi
base="https://github.com/$REPO/releases/download/v$version"

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT INT TERM
if [ "$mode" = node ]; then say "Downloading the RustPress $version Node.js app (linux-$arch)…"; else say "Downloading RustPress $version for $os-${arch}…"; fi
get "$base/$file" "$tmp/$file" || fail "download failed: $base/$file"
get "$base/SHA256SUMS.txt" "$tmp/SHA256SUMS.txt" || fail "couldn't download the checksums"

# The checksum file is signed with the release key; check the signature when openssl can.
if get "$base/SHA256SUMS.txt.sig" "$tmp/SHA256SUMS.txt.sig" 2>/dev/null && have openssl; then
  printf '%s\n' "$PUBKEY" > "$tmp/key.pem"
  if openssl pkeyutl -verify -pubin -inkey "$tmp/key.pem" -rawin -in "$tmp/SHA256SUMS.txt" -sigfile "$tmp/SHA256SUMS.txt.sig" >/dev/null 2>&1; then
    say "Signature: valid (RustPress release key)."
  else
    fail "the release signature doesn't match the RustPress release key; not installing"
  fi
else
  say "Signature: not checked (needs openssl 3); the checksum is still checked."
fi

expected=$(grep " $file\$" "$tmp/SHA256SUMS.txt" | cut -d' ' -f1)
[ -n "$expected" ] || fail "$file isn't in the checksum list"
if have sha256sum; then actual=$(sha256sum "$tmp/$file" | cut -d' ' -f1)
elif have shasum; then actual=$(shasum -a 256 "$tmp/$file" | cut -d' ' -f1)
else fail "sha256sum or shasum is needed to check the download"; fi
[ "$expected" = "$actual" ] || fail "checksum mismatch; the download is damaged or was changed"
say "Checksum: OK."

if [ "$mode" = node ]; then
  if [ -n "${RP_APP_DIR:-}" ]; then
    # On the host itself (over SSH): unpack into the app folder; the site's data stays outside it.
    have unzip || fail "unzip is needed to unpack the app (or leave RP_APP_DIR unset to keep the zip)"
    mkdir -p "$RP_APP_DIR" && unzip -oq "$tmp/$file" -d "$RP_APP_DIR" && chmod 755 "$RP_APP_DIR/rp"
    say "Node.js app ready in $RP_APP_DIR"
    where="the folder $RP_APP_DIR"
  else
    cp "$tmp/$file" "./$file" || fail "couldn't save $file here"
    say "Saved ./$file"
    where="./$file (upload it)"
  fi
  cat <<EOF

Next, in your host's panel (Hostinger: Websites › Add website › Node.js app):
  1. Create a Node.js app from $where.
  2. Framework: Express. Entry file: server.js. Node 18 or newer.
  3. Deploy, then open the site: the setup wizard starts.

The site's settings, database and uploads live in ~/rustpress-site on the host (outside the app
folder), so deploying a newer zip later keeps them. Set the app's RP_ROOT variable to use another folder.
Details: https://github.com/$REPO/blob/main/HOSTING.md#as-a-nodejs-app-preferred-where-the-host-offers-nodejs-apps
EOF
  exit 0
fi

tar -xzf "$tmp/$name.tar.gz" -C "$tmp"
[ -f "$tmp/$name/rp" ] || fail "the archive doesn't contain rp"
chmod 755 "$tmp/$name/rp"

dir="${RP_INSTALL_DIR:-}"
sudo=""
if [ -z "$dir" ] && [ "$os" = android ] && [ -n "${PREFIX:-}" ] && [ -w "$PREFIX/bin" ]; then
  dir="$PREFIX/bin" # Termux: already on PATH, no root
fi
if [ -z "$dir" ]; then
  if [ "$(id -u)" = 0 ] || { [ -d /usr/local/bin ] && [ -w /usr/local/bin ]; }; then
    dir=/usr/local/bin
  elif have sudo && { sudo -n true 2>/dev/null || { [ -r /dev/tty ] && { sudo -v </dev/tty; } 2>/dev/null; }; }; then
    # sudo works for this user (hosting-panel users such as CyberPanel's often have sudo but may not use it).
    dir=/usr/local/bin; sudo=sudo
  else
    dir="$HOME/.local/bin"
    have sudo && say "No sudo rights here: installing for this user only, in $dir."
  fi
fi
# Replace atomically: a running `rp` keeps working until it switches over (`rp update` does that).
put() { $sudo mkdir -p "$dir" && $sudo cp "$tmp/$name/rp" "$dir/.rp.new" && $sudo mv -f "$dir/.rp.new" "$dir/rp"; }
if ! put 2>/dev/null; then
  [ -z "${RP_INSTALL_DIR:-}" ] && [ "$dir" != "$HOME/.local/bin" ] || fail "couldn't write to $dir"
  dir="$HOME/.local/bin"; sudo=""
  say "Couldn't write to /usr/local/bin: installing for this user only, in $dir."
  put || fail "couldn't write to $dir"
fi
if [ "$os" = macos ]; then $sudo xattr -d com.apple.quarantine "$dir/rp" 2>/dev/null || true; fi

say "Installed $("$dir/rp" version) at $dir/rp"
case ":$PATH:" in
  *":$dir:"*) cmd=rp ;;
  *) cmd="$dir/rp"; say "($dir isn't on your PATH. To add it: echo 'export PATH=\"$dir:\$PATH\"' >> ~/.profile  then log in again)" ;;
esac
# Another rp earlier on PATH (an older install elsewhere) would run instead of this one.
first=""
old_ifs=$IFS; IFS=:
for p in $PATH; do
  if [ -x "$p/rp" ] && [ ! -d "$p/rp" ]; then first="$p/rp"; break; fi
done
IFS=$old_ifs
if [ -n "$first" ] && [ "$first" != "$dir/rp" ]; then
  say "Another rp at $first comes first on your PATH and would run instead. Remove it:  rm $first"
fi
# Shells remember where a command was found: after moving rp, "No such file or directory" means
# the shell still looks in the old place.
say "If your shell can't find rp or runs an old one, run:  hash -r   (or open a new terminal)"
user_note=""
[ "$(id -u)" = 0 ] || [ "$dir" != "$HOME/.local/bin" ] || user_note="
Without root (CyberPanel, cPanel, Plesk and other hosting panels): your panel's web server runs the site
through FastCGI or a reverse proxy, see https://github.com/$REPO/blob/main/HOSTING.md#6-shared-hosting-cgi-and-fastcgi
"
cat <<EOF

Next:
  $cmd serve --root ~/mysite                 try it: then open http://127.0.0.1:8080
  $cmd serve --root /srv/mysite --listen 0.0.0.0:8080    on a server (put Caddy or nginx in front for HTTPS)

Run it as a service, add HTTPS, back up and update: https://github.com/$REPO/blob/main/HOSTING.md
Later updates: $cmd update (or Dashboard › Updates); running sites switch over without downtime.
$user_note
EOF
