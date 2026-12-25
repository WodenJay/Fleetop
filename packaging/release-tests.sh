#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

case "$1" in
    pack)
        # Cargo embeds absolute paths to the CLI and fixture sources in the tests.
        # Keep the same checkout layout and each test's original working directory.
        root=${GITHUB_WORKSPACE//\\//}
        root=${root%/}
        cargo +stable test --workspace --locked --release --no-run --message-format=json-render-diagnostics |
            jq -r 'select(.executable and .profile.test) | [.manifest_path, .executable] | join("\t")' |
            tr '\\' '/' | tr -d '\r' |
            while IFS=$'\t' read -r manifest exe; do
                [[ $manifest == "$root/"* && $exe == "$root/target/release/"* ]]
                printf '%s\t%s\n' "${manifest%/Cargo.toml}" "${exe#"$root/"}"
            done > tests.tsv
        [[ -s tests.tsv ]]
        cli=target/release/fleetop
        if [[ $RUNNER_OS == Windows ]]; then cli+=.exe; fi
        cut -f2 tests.tsv | tar -cf tests.tar -T - tests.tsv "$cli"
        ;;
    run)
        tar -xf tests.tar
        [[ -s tests.tsv ]]
        while IFS=$'\t' read -r dir exe; do
            echo "Running $exe"
            binary=$PWD/$exe
            # The inventory test expands Cargo's package name from the environment.
            (cd "$dir" && CARGO_PKG_NAME="${dir##*/}" "$binary" </dev/null)
        done < tests.tsv
        ;;
    *) exit 2 ;;
esac
