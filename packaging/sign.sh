#!/usr/bin/env bash
set -euo pipefail
umask 077
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
if [[ $GITHUB_EVENT_NAME == push ]]; then
    printf '%s\n' "${UPDATE_SIGNING_KEY:?Missing release key}" > "$work/key"
    unset UPDATE_SIGNING_KEY
elif [[ $GITHUB_EVENT_NAME == workflow_dispatch ]]; then
    openssl genpkey -algorithm ED25519 -out "$work/key"
else
    exit 1
fi
openssl pkey -in "$work/key" -pubout -outform DER -out "$work/public.der"
if [[ $GITHUB_EVENT_NAME == push ]]; then
    tail -c 32 "$work/public.der" | cmp - src/update/public.key
fi
cd dist
files=(fleetop-"$1"-windows-x86_64.zip fleetop-"$1"-linux-{aarch64,x86_64}.AppImage
       fleetop-"$1"-macos-{aarch64,x86_64}.{dmg,zip}
       fleetop-cli-"$1"-windows-x86_64.zip
       fleetop-cli-"$1"-{linux,macos}-{aarch64,x86_64}.tar.gz)
[[ $(find . -mindepth 1 | wc -l) == ${#files[@]} ]]
sha256sum "${files[@]}" > SHA256SUMS
openssl pkeyutl -sign -rawin -inkey "$work/key" -in SHA256SUMS -out SHA256SUMS.sig
openssl pkeyutl -verify -rawin -pubin -inkey "$work/public.der" -keyform DER \
    -in SHA256SUMS -sigfile SHA256SUMS.sig
sha256sum --check SHA256SUMS
if [[ $GITHUB_EVENT_NAME == workflow_dispatch ]]; then
    cp "$work/public.der" simulation-public.der
fi
