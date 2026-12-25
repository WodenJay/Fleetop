export LC_ALL=C

# Guard each collect <vendor> heredoc with discovery. Emit one CSV row per
# physical chip: local,model,util%,usedMiB,totalMiB,MIG,physical-id. Use - for
# missing measurements. Under @fleetop:process emit job <local> <pid> <MiB|->
# and gpu <local> only for complete visibility. Exit nonzero on query failure.

absent() {
    printf '@fleetop:source %s\n@fleetop:gpu-status 127\n' "$1"
}

# Even four stalled sources fit inside the 15-second frame deadline.
# Only a section boundary commits the preceding query on timeout.
collect() {
    printf '@fleetop:source %s\n' "$1"
    rows=$(timeout -s KILL 3 sh -s 2>/dev/null)
    status=$?
    case "$status" in
        0) ;;
        124|137)
            # A stalled probe never gets to request its own fallback.
            if [ "$1" = nvidia ] && [ -n "$fleetop_nvidia" ]; then
                echo 'nvidia-compat split'
            fi
            section=$(printf '%s\n' "$rows" | awk '/^@fleetop:(process|conditions)$/ { section=$0 } END { print section }')
            if [ -z "$section" ]; then printf '@fleetop:gpu-status %s\n' "$status"; return; fi
            rows="${rows%"$section"*}$section
query-failed timeout" ;;
        *) printf '@fleetop:gpu-status %s\n' "$status"; return ;;
    esac
    printf '%s\n' "$rows" | tr -cd '\11\12\40-\176' | awk '
        /^@fleetop:(process|conditions)$/ {
            if (!done) print "@fleetop:gpu-status 0"
            done = 1
        }
        /^@fleetop:/ && !/^@fleetop:(process|conditions)$/ { print "invalid"; next }
        { print }
        END { if (!done) print "@fleetop:gpu-status 0" }
    '
}

hz=$(getconf CLK_TCK)
model=$(awk -F ': ' '/^model name[[:space:]]*:/ {print $2; exit}' /proc/cpuinfo 2>/dev/null | tr -cd '\40-\176')
printf '%s\n' '@fleetop:gpu'
readings=$(sources)
printf '%s\n' "$readings"
printf '%s\n' '@fleetop:system'
grep -E '^cpu[0-9]* ' /proc/stat
[ -z "$model" ] || printf 'model %s\n' "$model"
cores=$(getconf _NPROCESSORS_ONLN) && printf 'cores %s\n' "$cores"
read -r load < /proc/loadavg && printf 'load %s\n' "$load"
read -r uptime < /proc/uptime && printf 'uptime %s\n' "$uptime"
[ -z "$hz" ] || printf 'clock %s %s\n' "$hz" "${uptime%% *}"
grep -E '^(MemTotal|MemAvailable):' /proc/meminfo
if [ -r /var/run/utmp ] && sessions=$(users /var/run/utmp); then
    printf 'users %s\n' "$sessions"
fi

# A slow name service must not cost the device and system readings. Commit
# only a finished scan; in particular never hash a truncated command line.
pids=$(printf '%s\n' "$readings" | awk '$1 == "job" && $3 ~ /^[0-9]+$/ && !seen[$3]++ { print $3 }')
if command -v python3 >/dev/null &&
    details=$(printf '%s\n' "$pids" | timeout -s KILL 1 python3 -ISB - 3<&0 2>/dev/null <<'PY'
# PROCESS_READER
PY
); then
    printf '%s\n' "$details"
elif details=$(printf '%s\n' "$pids" | timeout -s KILL 1 sh -s 3<&0 2>/dev/null <<'DETAILS'
processes() {
    pids=$(cat <&3)
    [ -n "$pids" ] || return 0
    printf '%s\n' '@fleetop:process'
    for pid in $pids; do
        # Pin the directory across ps, like the Python reader. Reopening the
        # numeric path after ps could attach a replacement process's command.
        (
            CDPATH= cd "/proc/$pid" || exit 0
            fields=pid=,user:256=,pcpu=,etimes=
            row=$(ps -ww -q "$pid" -o "$fields") || row=$(ps -ww -p "$pid" -o "$fields")
            # A dead process can leave the directory open but stat unreadable.
            ticks=$(awk 'END { sub(/^.*\) /, ""); if ($20 ~ /^[0-9]+$/) print $20 }' stat)
            [ -n "$ticks" ] || exit 0
            set -f
            set -- $row
            if [ "$#" = 4 ] && [ "$1" = "$pid" ]; then
                printf 'ps %s %s %s %s\n' "$@"
            fi
            printf 'args %s %s ' "$pid" "$ticks"
            od -An -v -tx1 cmdline | tr -d ' \n'
            printf '\n'
        )
    done
}

# Use a single ps for login names, not lifetime %CPU or full command lines.
cpu_tasks() {
    ps -e -o pid=,user:256= | awk '
        NF == 2 && $1 ~ /^[0-9]+$/ {
            path = "/proc/" $1 "/stat"
            ok = (getline stat < path)
            close(path)
            if (ok != 1 || !match(stat, /^[0-9]+ \(.*\) /)) next
            name = substr(stat, 1, RLENGTH-2)
            sub(/^[0-9]+ \(/, "", name)
            gsub(/[^ -~]/, "?", name)
            split(substr(stat, RLENGTH+1), f, " ")
            if (f[12] ~ /^[0-9]+$/ && f[13] ~ /^[0-9]+$/ && f[20] ~ /^[0-9]+$/)
                print "task", $1, $2, f[20], f[12], f[13], name
        }
    ' | tr -cd '\12\40-\176'
}

cpu_tasks
processes
DETAILS
); then
    printf '%s\n' "$details"
fi
printf '%s\n' '@fleetop:end' || exit
