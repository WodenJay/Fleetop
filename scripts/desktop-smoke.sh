#!/usr/bin/env bash
# CI only: use the job's virtual display or the hosted Mac's hidden window.
set -euo pipefail
[[ ${GITHUB_ACTIONS:-} == true && $# == 1 ]]
exe=$PWD/$1
app=
resident=
root=$(mktemp -d /tmp/fleetop.XXXXXXXX)
cleanup() {
    trap '' INT TERM HUP
    for pid in "$app" "$resident"; do
        [[ -n $pid ]] || continue
        kill -KILL "$pid" 2>/dev/null || :
        wait "$pid" 2>/dev/null || :
    done
    rm -rf -- "$root"
}
trap cleanup EXIT
trap 'exit 1' INT TERM HUP
cd "$root"
export FLEETOP_HOME="$PWD" HOME="$PWD" TMPDIR="$PWD"
export XDG_CONFIG_HOME="$PWD/config" XDG_CACHE_HOME="$PWD/cache" XDG_DATA_HOME="$PWD/data"
unset FLEETOP_RESTART_DIR FLEETOP_RESUME FLEETOP_UPDATE_ERROR APPDIR APPIMAGE ARGV0
if [[ $exe == *.AppImage ]]; then
    # Own both child PIDs directly, without the runtime's extract-and-run wrapper.
    cp "$exe" Fleetop.AppImage
    ./Fleetop.AppImage --appimage-extract >/dev/null
    export APPIMAGE="$PWD/Fleetop.AppImage" APPDIR="$PWD/squashfs-root"
    exe=$APPDIR/AppRun
    mkdir .fleetop-ci
fi
"$exe" --fleetop-resident &
resident=$!
FLEETOP_RESTART_DIR=${APPIMAGE:+.fleetop-ci} "$exe" --ui-smoke --ci &
app=$!
for ((i=0; i<450; i++)); do
    kill -0 "$app"
    kill -0 "$resident"
    [[ -f dashboard.ready && -f window.ready ]] && break
    sleep .1
done
[[ -f dashboard.ready && -f window.ready && -f instance.port ]]
if [[ $OSTYPE == linux* ]]; then
    window=$(timeout 30 xdotool search --sync --onlyvisible --limit 1 --name Fleetop)
    xdotool windowsize "$window" 560 720
    sleep 2
else
    sleep 5
fi
if [[ -n ${APPIMAGE:-} ]]; then
    timeout 10 bash -c 'until test -f .fleetop-ci/ready; do sleep .1; done'
fi
kill -0 "$app"
kill -0 "$resident"
