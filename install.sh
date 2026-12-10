#!/bin/sh
# Installs cortexos + cortex-cli: two small binaries in ~/.local/bin. No toolchain, no cache.
#   curl -fsSL https://raw.githubusercontent.com/shahaklt/cortexos/main/install.sh | sh
# Private repo: run `gh auth login` first (or set GH_TOKEN). Updates later: `cortex-cli update`
# (also automatic once a day).
set -eu
REPO="shahaklt/cortexos"
DEST="${CORTEX_BIN_DIR:-$HOME/.local/bin}"
case "$(uname -s)-$(uname -m)" in
  Darwin-arm64) T=aarch64-apple-darwin ;;
  Darwin-x86_64) T=x86_64-apple-darwin ;;
  Linux-x86_64) T=x86_64-unknown-linux-gnu ;;
  *) echo "no prebuilt release for $(uname -s)-$(uname -m)" >&2; exit 1 ;;
esac
TOKEN="${GH_TOKEN:-${GITHUB_TOKEN:-$(gh auth token 2>/dev/null || true)}}"
TMP="$(mktemp -d)"; trap 'rm -rf "$TMP"' EXIT
api() { # $1 url  $2 accept
  if [ -n "$TOKEN" ]; then curl -fsSL -H "Authorization: Bearer $TOKEN" -H "Accept: $2" "$1"
  else curl -fsSL -H "Accept: $2" "$1"; fi
}
REL="$(api "https://api.github.com/repos/$REPO/releases/latest" application/vnd.github+json)" \
  || { echo "no release found (private repo? run: gh auth login)" >&2; exit 1; }
asset_url() { printf '%s' "$REL" | python3 -c 'import json,sys;n=sys.argv[1];print(next(a["url"] for a in json.load(sys.stdin)["assets"] if a["name"]==n))' "$1"; }
api "$(asset_url SHA256SUMS)" application/octet-stream > "$TMP/SHA256SUMS"
mkdir -p "$DEST"
for B in cortexos cortex-cli; do
  F="$B-$T"
  api "$(asset_url "$F")" application/octet-stream > "$TMP/$F"
  WANT="$(awk -v f="$F" '$2==f{print $1}' "$TMP/SHA256SUMS")"
  GOT="$(shasum -a 256 "$TMP/$F" | awk '{print $1}')"
  [ -n "$WANT" ] && [ "$WANT" = "$GOT" ] || { echo "checksum mismatch for $F" >&2; exit 1; }
  chmod 755 "$TMP/$F"; mv "$TMP/$F" "$DEST/$B"
done
cp "$DEST/cortex-cli" "$DEST/.cortex.new" && mv -f "$DEST/.cortex.new" "$DEST/cortex"
echo "installed cortexos, cortex-cli and cortex in $DEST"
case ":$PATH:" in *":$DEST:"*) ;; *) echo "add to PATH:  export PATH=\"$DEST:\$PATH\"" ;; esac
echo "run: cortex"
