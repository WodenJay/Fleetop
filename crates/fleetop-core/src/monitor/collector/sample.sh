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
            if [ -n "$2" ] && [ -n "$fleetop_format" ]; then
                echo "fleetop-format $2"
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

printf '%s\n' '@fleetop:gpu'
readings=$(sources)
printf '%s\n' "$readings"
printf '%s\n' '@fleetop:system'
if [ "$fleetop_cpu" = 1 ]; then
    hz=$(getconf CLK_TCK)
    model=$(awk -F ': ' '/^model name[[:space:]]*:/ {print $2; exit}' /proc/cpuinfo 2>/dev/null | tr -cd '\40-\176')
    awk '/^cpu[0-9]* / && NF >= 9 {
        total = 0
        for (i = 2; i <= 9; i++) total += $i
        printf "%s %.0f %.0f\n", $1, total, $5 + $6
    }' /proc/stat
    [ -z "$model" ] || printf 'model %s\n' "$model"
    cores=$(getconf _NPROCESSORS_ONLN) && printf 'cores %s\n' "$cores"
    read -r load < /proc/loadavg && printf 'load %s\n' "$load"
fi
read -r uptime < /proc/uptime && printf 'uptime %s\n' "$uptime"
[ "$fleetop_cpu" != 1 ] || [ -z "$hz" ] || printf 'clock %s %s\n' "$hz" "${uptime%% *}"
grep -E '^(MemTotal|MemAvailable):' /proc/meminfo
if [ -r /var/run/utmp ] && sessions=$(users /var/run/utmp); then
    printf 'users %s\n' "$sessions"
fi

# A slow name service must not cost the device and system readings. Commit
# only a finished scan; in particular never hash a truncated command line.
pids=$(printf '%s\n' "$readings" | awk '$1 == "job" && $3 ~ /^[0-9]+$/ && !seen[$3]++ { print $3 }')
if [ "$fleetop_cpu" = 0 ] && [ -z "$pids" ]; then
    :
elif command -v python3 >/dev/null &&
    details=$(printf '%s\n' "$pids" | timeout -s KILL 1 python3 -ISB - 3<&0 2>/dev/null <<'PY'
# PROCESS_READER
PY
); then
    printf '%s\n' "$details"
elif details=$(printf '%s\n' "$pids" | timeout -s KILL 1 sh -s 3<&0 2>/dev/null <<'DETAILS'
read_uid() {
    while read -r field real effective rest; do
        if [ "$field" = Uid: ]; then [ -n "$effective" ]; return; fi
    done < status
    return 1
}

processes() {
    pids=$(cat <&3)
    [ -n "$pids" ] || return 0
    printf '%s\n' '@fleetop:process'
    {
        # Capture argv before ps can observe a replacement. Pin the directory
        # during the reads and check the effective UID on both sides of argv.
        for pid in $pids; do
            (
                CDPATH= cd "/proc/$pid" || exit 0
                read_uid || exit 0
                uid=$effective
                ticks=$(awk 'END { sub(/^.*\) /, ""); if ($20 ~ /^[0-9]+$/) print $20 }' stat)
                [ -n "$ticks" ] || exit 0
                args=$(od -An -v -tx1 cmdline) || args=
                digest=
                if [ -n "$args" ] && command -v sha256sum >/dev/null; then
                    digest=$(sha256sum cmdline) || digest=
                fi
                read_uid && [ "$uid" = "$effective" ] || exit 0
                [ -z "$digest" ] || printf 'digest %s %s\n' "$pid" "${digest%% *}"
                printf 'args %s %s %s ' "$pid" "$uid" "$ticks"
                printf '%s' "$args" | tr -d ' \n'
                printf '\n'
            )
        done
        fields=pid=,euid=,user:256=,etimes=
        if [ "$fleetop_cpu" = 1 ]; then fields=pid=,euid=,user:256=,pcpu=,etimes=; fi
        ps -ww -p "$(printf '%s' "$pids" | tr '\n' ',')" -o "$fields"
    } | awk '
        $1 == "digest" { digest[$2] = $3; next }
        $1 == "args" { uid[$2] = $3; start[$2] = $4; argv[$2] = $5; next }
        (NF == 4 || NF == 5) && ($1 in uid) && $2 == uid[$1] {
            path = "/proc/" $1 "/stat"
            ok = (getline stat < path)
            close(path)
            if (ok != 1 || !sub(/^.*\) /, "", stat)) next
            split(stat, f, " ")
            if (f[20] != start[$1]) next
            if (digest[$1]) print "digest", $1, digest[$1]
            print "ps", $1, $3, (NF == 5 ? $4 : "-"), $NF
            print "args", $1, start[$1], argv[$1]
        }
    '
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
                printf "t %s %s %s %.0f %s\n", $1, $2, f[20], f[12]+f[13], name
        }
    ' | tr -cd '\12\40-\176'
}

[ "$fleetop_cpu" = 1 ] && cpu_tasks
processes
DETAILS
); then
    printf '%s\n' "$details"
fi
printf '%s\n' '@fleetop:end' || exit
