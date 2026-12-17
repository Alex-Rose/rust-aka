#!/bin/sh
# Upgrade aka to the latest GitHub release.
#
# Downloads the Linux binary and SHA256SUMS into a temporary directory under
# /tmp, verifies the checksum, installs the binary, restarts the service and
# rolls back to the previous binary if the service does not stay up.
# The temporary directory is always removed.
#
#   sudo sh upgrade.sh
#
# Overrides: AKA_REPO (owner/repo), AKA_RELEASE_URL (base URL of the assets),
# AKA_ASSET, AKA_BIN, AKA_SERVICE.
set -eu

REPO="${AKA_REPO:-Alex-Rose/rust-aka}"
BASE="${AKA_RELEASE_URL:-https://github.com/$REPO/releases/latest/download}"
ASSET="${AKA_ASSET:-aka-x86_64-linux}"
BIN="${AKA_BIN:-/usr/local/bin/aka}"
SERVICE="${AKA_SERVICE:-aka.service}"

die() { echo "upgrade: $*" >&2; exit 1; }

[ "$(id -u)" -eq 0 ] || die "must run as root"
for cmd in curl sha256sum systemctl install mktemp; do
  command -v "$cmd" >/dev/null 2>&1 || die "missing command: $cmd"
done

tmp=$(mktemp -d /tmp/aka-upgrade.XXXXXXXX)
trap 'rm -rf "$tmp"' EXIT
trap 'exit 130' INT
trap 'exit 143' HUP TERM
cd "$tmp"

fetch() { curl -fsSL --proto '=https' --tlsv1.2 --retry 3 -o "$1" "$BASE/$1"; }

echo "Downloading $ASSET from $BASE"
fetch SHA256SUMS || die "cannot download SHA256SUMS"
fetch "$ASSET" || die "cannot download $ASSET"

# --ignore-missing skips listed files we did not download, so first make sure
# our asset is listed at all.
awk -v a="$ASSET" '$2 == a || $2 == "*" a { found = 1 } END { exit !found }' SHA256SUMS ||
  die "$ASSET is not listed in SHA256SUMS"
sha256sum --check --ignore-missing --strict SHA256SUMS || die "checksum verification failed"

new=$(sha256sum "$ASSET" | cut -d' ' -f1)
if [ -f "$BIN" ]; then
  old=$(sha256sum "$BIN" | cut -d' ' -f1)
  if [ "$old" = "$new" ]; then
    echo "Already up to date ($(echo "$new" | cut -c1-12))."
    exit 0
  fi
  cp -p "$BIN" "$BIN.old"
fi

# Install next to the target, then rename: replacing a running binary in place fails.
install -m 0755 -o root -g root "$ASSET" "$BIN.new"
mv -f "$BIN.new" "$BIN"

stays_up() {
  systemctl restart "$SERVICE" || return 1
  restarts=$(systemctl show -p NRestarts --value "$SERVICE")
  sleep 3
  [ "$(systemctl show -p ActiveState --value "$SERVICE")" = active ] &&
    [ "$(systemctl show -p NRestarts --value "$SERVICE")" = "$restarts" ]
}

if stays_up; then
  rm -f "$BIN.old"
  echo "Upgraded $BIN to $(echo "$new" | cut -c1-12) and restarted $SERVICE."
  exit 0
fi

echo "upgrade: $SERVICE did not stay up with the new binary" >&2
journalctl -u "$SERVICE" -n 10 --no-pager >&2 || true
if [ -f "$BIN.old" ]; then
  mv -f "$BIN.old" "$BIN"
  systemctl restart "$SERVICE" && echo "upgrade: rolled back to the previous binary" >&2
fi
exit 1
