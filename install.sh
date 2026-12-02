#!/bin/sh
# Install RustPress (the `rp` program) on Linux or macOS:
#
#   curl -fsSL https://raw.githubusercontent.com/Witsberry/RustPress/main/install.sh | sh
#
# It downloads the latest release for this computer, checks its SHA-256 checksum and the
# release signature, and installs `rp` into /usr/local/bin (or ~/.local/bin without root).
# Nothing else is installed or changed.
#
# Options (environment variables):
#   RP_VERSION=0.1.1         a specific version instead of the latest
#   RP_INSTALL_DIR=/opt/bin  where to put `rp`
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

case "$(uname -s)" in
  Linux) os=linux ;;
  Darwin) os=macos ;;
  *) fail "this installer is for Linux and macOS; on Windows download the .zip from https://github.com/$REPO/releases" ;;
esac
case "$(uname -m)" in
  x86_64 | amd64) arch=x64 ;;
  aarch64 | arm64) arch=arm64 ;;
  *) fail "no RustPress build for $(uname -m) yet" ;;
esac

version="${RP_VERSION:-}"
if [ -z "$version" ]; then
  version=$(get_text "https://api.github.com/repos/$REPO/releases/latest" | sed -n 's/.*"tag_name": *"v\{0,1\}\([^"]*\)".*/\1/p' | head -n 1)
  [ -n "$version" ] || fail "couldn't find the latest release of $REPO"
fi
version="${version#v}"
name="rustpress-$version-$os-$arch"
base="https://github.com/$REPO/releases/download/v$version"

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT INT TERM
say "Downloading RustPress $version for $os-${arch}…"
get "$base/$name.tar.gz" "$tmp/$name.tar.gz" || fail "download failed: $base/$name.tar.gz"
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

expected=$(grep " $name.tar.gz\$" "$tmp/SHA256SUMS.txt" | cut -d' ' -f1)
[ -n "$expected" ] || fail "$name.tar.gz isn't in the checksum list"
if have sha256sum; then actual=$(sha256sum "$tmp/$name.tar.gz" | cut -d' ' -f1)
elif have shasum; then actual=$(shasum -a 256 "$tmp/$name.tar.gz" | cut -d' ' -f1)
else fail "sha256sum or shasum is needed to check the download"; fi
[ "$expected" = "$actual" ] || fail "checksum mismatch; the download is damaged or was changed"
say "Checksum: OK."

tar -xzf "$tmp/$name.tar.gz" -C "$tmp"
[ -f "$tmp/$name/rp" ] || fail "the archive doesn't contain rp"
chmod 755 "$tmp/$name/rp"

dir="${RP_INSTALL_DIR:-}"
sudo=""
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
