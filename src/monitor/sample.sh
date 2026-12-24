export LC_ALL=C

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

# Guard each collect <vendor> heredoc with discovery. Emit one CSV row per
# physical chip: local,model,util%,usedMiB,totalMiB,MIG,physical-id. Use - for
# missing measurements. Under @fleetop:process emit job <local> <pid> <MiB|->
# and gpu <local> only for complete visibility. Exit nonzero on query failure.
sources() {
    if command -v nvidia-smi >/dev/null; then
        collect nvidia <<'NVIDIA'
fields=index,name,utilization.gpu,memory.used,memory.total
inventory=$(nvidia-smi --query-gpu="$fields,mig.mode.current,uuid" --format=csv,noheader,nounits 2>&1)
status=$?
# Older drivers reject the MIG query field with exit code 2.
if [ "$status" = 2 ]; then
    inventory=$(nvidia-smi --query-gpu="$fields,uuid" --format=csv,noheader,nounits 2>&1)
    status=$?
fi
[ "$inventory" = 'No devices were found' ] && exit 0
[ "$status" = 0 ] || exit 1
printf '%s\n' "$inventory" '@fleetop:process'
# XML includes graphics as well as compute jobs. Use enumeration order only
# when the UUID is absent; minor_number is a device node, not the GPU index.
# A failed query can still identify occupants. Invalidate empty results only.
xml=$(nvidia-smi -q -x) || printf '%s\n' 'query-failed'
printf '%s\n' "$xml" | awk -F '[<>]' '
    BEGIN { ordinal = -1 }
    !inside && $2 ~ /^gpu id=/ { gpu = ++ordinal; next }
    !inside && $2 == "uuid" && $3 ~ /^GPU-/ { gpu = $3; next }
    /^[[:space:]]*<processes>[[:space:]]*$/ && !inside { inside = 1; next }
    !inside || /^[[:space:]]*$/ { next }
    /^[[:space:]]*<process_info>[[:space:]]*$/ && !pending {
        pending = 1; pid = ""; mib = "-"; next
    }
    pending && $2 == "pid" && $3 ~ /^[0-9]+$/ { pid = $3; next }
    pending && $2 == "used_memory" {
        if ($3 ~ /^[0-9]+ MiB$/) mib = $3 + 0
        next
    }
    pending && $2 ~ /^(type|process_name|gpu_instance_id|compute_instance_id|protected_memory)$/ { next }
    /^[[:space:]]*<\/process_info>[[:space:]]*$/ && pending {
        if (pid) print "job", gpu, pid, mib
        else failed = 1
        pending = 0; next
    }
    /^[[:space:]]*<\/processes>[[:space:]]*$/ && !pending {
        if (!failed) print "gpu", gpu
        inside = 0; lists++; next
    }
    { failed = 1 }
    END { if (ordinal < 0 || lists != ordinal + 1 || inside || failed) print "query-failed" }
'
printf '%s\n' '@fleetop:conditions'
if conditions=$(nvidia-smi --query-gpu=index,temperature.gpu,power.draw,power.limit,fan.speed,clocks.current.sm,clocks.current.memory --format=csv,noheader,nounits); then
    printf '%s\n' "$conditions"
else
    printf '%s\n' 'query-failed'
fi
NVIDIA
    fi
    # amd source
    # ascend source
    # tpu source
    # Additional sources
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
