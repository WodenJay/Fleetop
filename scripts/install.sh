#!/bin/sh
# Keep the entire installer in one command so a truncated pipe cannot run it.
(
    set -eu
    fail() { printf '%s\n' "$1" >&2; exit 1; }
    case $(uname -s) in
        Darwin) os=macos ;;
        Linux) os=linux ;;
        *) fail 'Fleetop requires macOS or Linux.' ;;
    esac
    case $(uname -m) in
        x86_64|amd64) arch=x86_64 ;;
        arm64|aarch64) arch=aarch64 ;;
        *) fail 'Fleetop requires x86_64 or arm64.' ;;
    esac

    releases=https://github.com/WodenJay/Fleetop/releases
    url=$(curl -fsSL -o /dev/null -w '%{url_effective}' "$releases/latest")
    tag=${url#"$releases/tag/"}
    valid_version() {
        case $1 in ''|*[!0-9.]*) return 1 ;; esac
        printf '%s\n' "$1" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$'
    }
    latest=${tag#v}
    [ "$tag" = "v$latest" ] && valid_version "$latest" || fail 'Invalid Fleetop release tag.'
    bin=${HOME:?}/.local/bin
    exe=$bin/fleetop
    mkdir -p "$bin"
    install_release() {
        base=$releases/download/$tag
        asset=fleetop-cli-$tag-$os-$arch.tar.gz
        temp=$(mktemp -d "$bin/.fleetop.XXXXXXXX")
        trap 'rm -rf "$temp"' EXIT
        curl -fsSL "$base/SHA256SUMS" > "$temp/sums"
        expected=$(awk -v name="$asset" '
            length($1) == 64 && $1 ~ /^[0-9a-fA-F]+$/ && $0 == $1 "  " name { count++; hash = tolower($1) }
            END { if (count != 1) exit 1; print hash }
        ' "$temp/sums") || fail "Expected one SHA256SUMS entry for $asset."
        curl -fsSL "$base/$asset" > "$temp/$asset"
        if command -v sha256sum >/dev/null; then
            actual=$(sha256sum < "$temp/$asset")
        else
            actual=$(shasum -a 256 < "$temp/$asset")
        fi
        [ "${actual%% *}" = "$expected" ] || fail "Checksum mismatch for $asset."
        tar -xzf "$temp/$asset" -C "$temp" fleetop
        chmod 755 "$temp/fleetop"
        mv -f "$temp/fleetop" "$exe"
    }

    if [ -e "$exe" ]; then
        version=$("$exe" --version)
        current=${version#fleetop }
        [ "$version" = "fleetop $current" ] && valid_version "$current" || fail "Cannot determine the installed version of $exe."
        newest=$(printf '%s\n' "$latest" "$current" | sort -t. -k1,1n -k2,2n -k3,3n | tail -n 1)
        if [ "$newest" != "$current" ]; then install_release; fi
    else
        install_release
    fi

    add_path() {
        if ! grep -Fqx "$line" "$1" 2>/dev/null; then
            printf '\n%s\n' "$line" >> "$1"
        fi
    }
    case :$PATH: in
        *:"$bin":*) ;;
        *)
            line='case :$PATH: in *:"$HOME/.local/bin":*) ;; *) export PATH="$HOME/.local/bin:$PATH" ;; esac'
            shell=${SHELL:-sh}
            case ${shell##*/} in
                zsh) add_path "${ZDOTDIR:-$HOME}/.zshrc" ;;
                bash)
                    if [ -f "$HOME/.bash_profile" ]; then add_path "$HOME/.bash_profile"
                    elif [ -f "$HOME/.bash_login" ]; then add_path "$HOME/.bash_login"
                    else add_path "$HOME/.profile"; fi
                    if [ "$os" = linux ]; then add_path "$HOME/.bashrc"; fi ;;
                fish)
                    line='fish_add_path "$HOME/.local/bin"'
                    config=${XDG_CONFIG_HOME:-$HOME/.config}/fish
                    mkdir -p "$config"
                    add_path "$config/config.fish" ;;
                *) add_path "$HOME/.profile" ;;
            esac
            printf '%s\n' 'Open a new terminal to use fleetop.' ;;
    esac
    # The first standalone CLI release predates installation registration.
    if [ "$tag" != v1.0.0 ] || [ "${current:-1.0.0}" != 1.0.0 ]; then
        "$exe" --register-install
    fi
    printf 'Fleetop CLI installed at %s\n' "$exe"
)
