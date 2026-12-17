#!/bin/sh
# Build the release assets into dist/ with version-less names, so that
# https://github.com/<owner>/<repo>/releases/latest/download/<asset> always
# points at the newest build:
#
#   aka-x86_64-linux         static Linux binary (musl)
#   aka-x86_64-windows.exe   Windows binary (only when building on Windows)
#   LICENSE, THIRD-PARTY-LICENSES.txt
#   SHA256SUMS               checksums of all of the above, LF line endings
#
# Run from any directory; on Windows use Git Bash.
set -eu
cd "$(dirname "$0")/.."

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
tag=$(git describe --exact-match --tags HEAD 2>/dev/null || true)
if [ "$tag" != "v$version" ]; then
  echo "package-release: HEAD is not tagged v$version (tag: ${tag:-none})" >&2
  exit 1
fi
if [ -n "$(git status --porcelain --untracked-files=no)" ]; then
  echo "package-release: working tree has uncommitted changes" >&2
  exit 1
fi

# Keep build-machine paths out of the binaries: panic locations in
# dependencies otherwise embed the absolute cargo registry path (which
# contains the local user name). Paths are mapped at build time only.
native_path() { if command -v cygpath >/dev/null 2>&1; then cygpath -w "$1"; else printf '%s' "$1"; fi; }
cargo_home=$(native_path "${CARGO_HOME:-$HOME/.cargo}")
repo_dir=$(native_path "$(pwd)")
sep=$(printf '\037')
CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$cargo_home=/cargo$sep--remap-path-prefix=$repo_dir=/build"
export CARGO_ENCODED_RUSTFLAGS
unset RUSTFLAGS

cargo test --locked --quiet
cargo build-linux --locked

rm -rf dist
mkdir dist
cp target/x86_64-unknown-linux-musl/release/aka dist/aka-x86_64-linux

case "$(rustc -vV | sed -n 's/^host: //p')" in
  *windows*)
    cargo build --release --locked
    cp target/release/aka.exe dist/aka-x86_64-windows.exe
    ;;
  *) echo "package-release: not on Windows, skipping the Windows binary" >&2 ;;
esac

# Refuse to publish binaries that still contain local paths.
for leak in "$cargo_home" "$repo_dir" "$(native_path "$HOME")" "$HOME"; do
  for alt in "$leak" "$(printf '%s' "$leak" | tr '\\' '/')"; do
    if grep -a -q -F -- "$alt" dist/aka-*; then
      echo "package-release: a binary still contains a local path ($alt)" >&2
      exit 1
    fi
  done
done

cp LICENSE THIRD-PARTY-LICENSES.txt dist/
(
  cd dist
  # tr guarantees LF line endings whatever sha256sum does on this platform.
  sha256sum -- aka-* LICENSE THIRD-PARTY-LICENSES.txt | tr -d '\r' > SHA256SUMS
  sha256sum --check --strict SHA256SUMS >/dev/null
)
echo "Release v$version assets in dist/:"
ls -l dist
