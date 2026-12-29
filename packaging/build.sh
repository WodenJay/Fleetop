#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

if [[ $RUNNER_OS != Windows ]]; then
    exec cargo +stable build --workspace --locked --release
fi

# Favor size in the desktop UI but keep monitoring and statistics optimized for speed.
CARGO_PROFILE_RELEASE_OPT_LEVEL=s cargo +stable build --locked --release -p fleetop-gui \
    --config profile.release.package.fleetop-core.opt-level=3 \
    --config profile.release.package.libsqlite3-sys.opt-level=3 \
    --config profile.release.package.zstd-sys.opt-level=3 \
    --config profile.release.package.liblzma-sys.opt-level=3

# Avoid GUI-only codecs in the CLI, but retain the JSON key order of workspace builds.
CARGO_PROFILE_RELEASE_LTO=fat cargo +stable build --locked --release -p fleetop-cli \
    --features serde_json/preserve_order
