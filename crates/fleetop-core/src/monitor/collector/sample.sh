export LC_ALL=C

# Guard each collect <vendor> heredoc with discovery. Emit one CSV row per
# physical chip: local,model,util%,usedMiB,totalMiB,MIG,physical-id. Use - for
# missing measurements. Under @fleetop:process emit job <local> <pid> <MiB|->
# and gpu <local> only for complete visibility. Exit nonzero on query failure.

# Bound the whole source, not each subquery. Even four stalled sources fit
# inside the 15-second frame deadline. Never publish partial timeout output.
collect() {
    printf '@fleetop:source %s\n' "$1"
    if rows=$(timeout -s KILL 3 sh -s); then
        # Keep remote diagnostics and invalid bytes out of the frame protocol.
        printf '%s\n' "$rows" | tr -cd '\11\12\40-\176' | awk '
            /^@fleetop:(process|conditions)$/ {
                if (!done) print "@fleetop:gpu-status 0"
                done = 1
            }
            /^@fleetop:/ && !/^@fleetop:(process|conditions)$/ { print "invalid"; next }
            { print }
            END { if (!done) print "@fleetop:gpu-status 0" }
        '
    else
        printf '%s\n' '@fleetop:gpu-status 1'
    fi
}

processes() {
    pids=$(printf '%s\n' "$1" | awk '$1 == "job" && $3 ~ /^[0-9]+$/ && !seen[$3]++ { print $3 }')
    [ -n "$pids" ] || return
    printf '%s\n' '@fleetop:process'
    ps -ww -p "$(printf '%s' "$pids" | tr '\n' ',')" -o pid=,user:256=,pcpu=,etimes= |
        awk 'NF == 4 { print "ps", $1, $2, $3, $4 }'
    for pid in $pids; do
        # stat field 22 follows the parenthesized name (which can contain ')').
        ticks=$(awk 'END { sub(/^.*\) /, ""); if ($20 ~ /^[0-9]+$/) print $20 }' "/proc/$pid/stat")
        # Never send arbitrary argv bytes, including newlines, as frame lines.
        printf 'args %s %s ' "$pid" "${ticks:--}"
        od -An -v -tx1 "/proc/$pid/cmdline" | tr -d ' \n'
        printf '\n'
    done
}

while :; do
    printf '%s\n' '@fleetop:gpu'
    readings=$(sources)
    printf '%s\n' "$readings"
    processes "$readings"
    printf '%s\n' '@fleetop:system'
    read -r cpu < /proc/stat && printf '%s\n' "$cpu"
    cores=$(getconf _NPROCESSORS_ONLN) && printf 'cores %s\n' "$cores"
    read -r load < /proc/loadavg && printf 'load %s\n' "$load"
    read -r uptime < /proc/uptime && printf 'uptime %s\n' "$uptime"
    grep -E '^(MemTotal|MemAvailable):' /proc/meminfo
    if [ -r /var/run/utmp ] && sessions=$(users /var/run/utmp); then
        printf 'users %s\n' "$sessions"
    fi
    printf '%s\n' '@fleetop:end' || exit
    sleep 1
done
