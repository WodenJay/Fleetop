#!/bin/sh
# Run on macOS and Linux in CI. Serve a local release to the piped installer.
set -eu
cd "$(dirname "$0")"
HOME=$(mktemp -d)
export HOME
trap 'rm -rf "$HOME"' EXIT
export SHELL=/bin/zsh PATH="$HOME:$PATH"
case $(uname -s) in Darwin) os=macos ;; Linux) os=linux ;; esac
case $(uname -m) in arm64|aarch64) arch=aarch64 ;; x86_64) arch=x86_64 ;; esac
asset=fleetop-cli-v1.10.0-$os-$arch.tar.gz
cat > "$HOME/curl" <<'EOF'
#!/bin/sh
set -eu
base=https://github.com/WodenJay/Fleetop/releases
for url do :; done
case $url in
    "$base/latest") printf '%s/tag/v1.10.0' "$base" ;;
    "$base/download/v1.10.0/"*) cat "$HOME/${url##*/}" ;;
    *) exit 1 ;;
esac
EOF
cat > "$HOME/fleetop" <<'EOF'
#!/bin/sh
case $1 in
    --version) echo "fleetop $(cat "$HOME/version")" ;;
    --register-install) printf x >> "$0.calls" ;;
    *) exit 1 ;;
esac
EOF
chmod +x "$HOME/curl" "$HOME/fleetop"
tar -czf "$HOME/$asset" -C "$HOME" fleetop
(cd "$HOME" && shasum -a 256 "$asset" > SHA256SUMS)
install_cli() { cat install.sh | sh; }
install_cli
exe=$HOME/.local/bin/fleetop
[ "$(cat "$exe.calls")" = x ]
echo 1.9.0 > "$HOME/version"
mv "$HOME/SHA256SUMS" "$HOME/sums"
for invalid in "$(cat "$HOME/sums").other" "$(cat "$HOME/sums" "$HOME/sums")" "$(printf '%064d  %s' 0 "$asset")"; do
    printf '%s\n' "$invalid" > "$HOME/SHA256SUMS"
    if install_cli; then exit 1; fi
done
mv "$HOME/sums" "$HOME/SHA256SUMS"
install_cli
rm "$HOME/$asset"
for version in 1.10.0 1.11.0; do
    echo "$version" > "$HOME/version"
    install_cli
done
[ "$(cat "$exe.calls")" = xxxx ]
[ "$(grep -c '.local/bin' "$HOME/.zshrc")" = 1 ]
. "$HOME/.zshrc"
[ "$(command -v fleetop)" = "$exe" ]
