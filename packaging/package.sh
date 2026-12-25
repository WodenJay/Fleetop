#!/usr/bin/env bash
set -euo pipefail

if [[ $# -lt 2 || $# -gt 3 || ! $1 =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    echo 'Usage: bash packaging/package.sh vX.Y.Z <os>-<arch> [bin-directory]' >&2
    exit 2
fi
cd "$(dirname "$0")/.."
version=${1#v}
target=$2
arch=${target#*-}
bin=${3:-target/release}
binary=$bin/fleetop-gui
assets=crates/fleetop-gui/assets
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
output="$work/fleetop-$1-$target"

case "$target" in
    windows-x86_64) ext=exe; python packaging/windows.py "$binary.exe" "$output.exe" ;;
    macos-aarch64|macos-x86_64) ext=zip; source packaging/macos.sh >&2 ;;
    linux-aarch64|linux-x86_64) ext=AppImage; source packaging/linux.sh >&2 ;;
    *) echo "Unsupported target: $target" >&2; exit 2 ;;
esac

# Only expose verified packages to the artifact upload step.
mkdir -p dist
mv "$output".* dist/
printf 'dist/%s.%s\n' "${output##*/}" "$ext"
