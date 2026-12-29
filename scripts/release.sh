#!/usr/bin/env bash
# From a clean main with the version bump committed:
# bash scripts/release.sh vX.Y.Z < notes.md   # Markdown bullets, no heading
# bash scripts/release.sh --verify vX.Y.Z     # Read-only, including after a CI rerun
set -euo pipefail
cd "$(dirname "$0")/.."
export GH_REPO=WodenJay/Fleetop

die() { echo "$*" >&2; exit 1; }

# Keep shared Windows binaries locked until the tests finish using them.
run_cargo() {
    if [[ ${OS:-} == Windows_NT ]]; then
        pwsh -File scripts/cargo-worktree.ps1 "$@"
    else
        cargo "$@"
    fi
}

# Buffer each read so a failed attempt can't leak partial JSON to the caller.
gh_read() {
    local delay output
    for delay in 0 5 10 20 40; do
        if (( delay )); then sleep "$delay" || return 1; fi
        if output=$(gh "$@"); then
            printf '%s\n' "$output"
            return 0
        fi
    done
    return 1
}

# Match the push, not a PR, rehearsal, or another commit on the same ref.
wait_for_ci() {
    local workflow=$1 ref=$2 run='' state failed job deadline=$((SECONDS + 180))
    while [[ -z $run ]]; do
        run=$(gh_read run list -w "$workflow" --event push --commit "$sha" \
            --json headBranch,databaseId --jq "[.[] | select(.headBranch == \"$ref\")][0].databaseId // empty")
        [[ -n $run ]] && break
        (( SECONDS < deadline )) || die "Timed out locating $workflow for $ref at $sha; CI status unknown"
        sleep 5
    done
    local url="https://github.com/$GH_REPO/actions/runs/$run"
    echo "$workflow: $url"
    deadline=$((SECONDS + 7200))
    while (( SECONDS < deadline )); do
        state=$(gh_read run view "$run" --json status,conclusion,jobs) || die "Cannot query CI; check $url"
        failed=$(jq -r '.jobs[] | select(.status == "completed" and .conclusion != "success") |
            "\(.name): \(.conclusion) \([.steps[]? | select(.conclusion == "failure") | .name] | join(", "))"' <<< "$state")
        if [[ -n $failed ]] || jq -e '.status == "completed" and .conclusion != "success"' <<< "$state" >/dev/null; then
            echo "$failed" >&2
            # Workflow-level logs aren't available while other jobs are running.
            for job in $(jq -r '.jobs[] | select(.conclusion == "failure") | .databaseId // empty' <<< "$state"); do
                gh api --allow-escape-sequences "repos/$GH_REPO/actions/jobs/$job/logs" |
                    tail -60 | jq -Rr 'gsub("\u001b\\[[0-?]*[ -/]*[@-~]"; "") | gsub("[[:cntrl:]]"; "")' >&2 ||
                    echo "Logs unavailable: $url/job/$job" >&2
            done
            die "CI did not pass: $url"
        fi
        if jq -e '.status == "completed" and .conclusion == "success" and (.jobs | length > 0)' <<< "$state" >/dev/null; then
            return 0
        fi
        sleep 20
    done
    die "Local wait timed out; CI may still be running: $url"
}

verify_release() {
    local tag=$1 version=${1#v} crate
    source packaging/assets.sh "$tag"
    gh_read release view "$tag" --json tagName,isDraft,assets,body,url | jq -er --arg tag "$tag" --args '
        select(.tagName == $tag and (.isDraft | not) and (.body | contains("## CHANGELOG"))) |
        select(([.assets[].name] | sort) == ($ARGS.positional | sort)) | .url' "${files[@]}" SHA256SUMS SHA256SUMS.sig
    for crate in fleetop-core fleetop-gui fleetop-cli; do
        curl -fsS --max-time 30 --retry 3 -A "Fleetop release (https://github.com/$GH_REPO)" \
            "https://crates.io/api/v1/crates/$crate/$version" | jq -er --arg v "$version" '
            .version | select(.num == $v and (.yanked | not)) | "https://crates.io/crates/\(.crate)/\(.num)"'
    done
}

usage='Usage: bash scripts/release.sh vX.Y.Z < notes.md | bash scripts/release.sh --verify vX.Y.Z'
if [[ ${1:-} == --verify ]]; then
    [[ $# == 2 && $2 =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "$usage"
    verify_release "$2"
    exit 0
fi
[[ $# == 1 && $1 =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ && ! -t 0 ]] || die "$usage"
tag=$1
notes=$(tr -d '\r')
[[ $notes == '- '* && $notes =~ [^[:space:]-] ]] || die 'Provide changelog bullets starting with "- "'
[[ $(git branch --show-current) == main ]] || die 'Release from main only'
[[ $(git remote get-url --push origin) =~ ^(https://github.com/|git@github.com:)WodenJay/Fleetop(\.git)?$ ]] || die 'Unexpected origin'
sha=$(git rev-parse HEAD)
clean() {
    local status
    status=$(git status --porcelain)
    [[ -z $status && $(git rev-parse HEAD) == "$sha" ]] || die 'Expected a clean, unchanged checkout'
}
clean
version=$(cargo metadata --locked --no-deps --format-version=1 | jq -er '[.packages[].version] | unique | select(length == 1) | first')
[[ $tag == "v$version" ]] || die "Expected v$version from Cargo.toml"
remote_tag=$(git ls-remote origin "refs/tags/$tag")
if [[ -n $remote_tag ]] || git show-ref --verify --quiet "refs/tags/$tag"; then die "Tag already exists: $tag"; fi
gh auth status >/dev/null
run_cargo fmt --all -- --check
run_cargo clippy --workspace --locked --all-targets --all-features -- -D warnings
run_cargo test --workspace --locked --all-targets --all-features
clean
git push --no-follow-tags origin "$sha:refs/heads/main"
wait_for_ci desktop.yml main
clean
remote_main=$(git ls-remote origin refs/heads/main)
[[ ${remote_main%%[[:space:]]*} == "$sha" ]] || die 'Remote main moved during CI'
printf '## CHANGELOG\n\n%s\n' "$notes" | git tag -a "$tag" "$sha" --cleanup=verbatim -F -
git push --no-follow-tags origin "refs/tags/$tag"
wait_for_ci release.yml "$tag"

verify_release "$tag"
