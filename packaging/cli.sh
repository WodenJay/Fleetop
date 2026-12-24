#!/usr/bin/env bash
set -euo pipefail

if [[ $# -lt 2 || $# -gt 3 || ! $1 =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    echo 'Usage: bash packaging/cli.sh vX.Y.Z <os>-<arch> [bin-directory]' >&2
    exit 2
fi
bin=${3:-target/release}
asset=dist/fleetop-cli-$1-$2
mkdir -p dist
case "$2" in
    windows-x86_64)
        asset+=.zip
        python -m zipfile -c "$asset" "$bin/fleetop.exe"
        ;;
    macos-aarch64|macos-x86_64|linux-aarch64|linux-x86_64)
        asset+=.tar.gz
        tar -czf "$asset" -C "$bin" fleetop
        ;;
    *) echo "Unsupported target: $2" >&2; exit 2 ;;
esac
printf '%s\n' "$asset"
