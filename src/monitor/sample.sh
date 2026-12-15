export LC_ALL=C
fields=index,name,utilization.gpu,memory.used,memory.total
mig=,mig.mode.current
# XML includes graphics as well as compute jobs. GPU elements follow physical
# enumeration order; minor_number is a device node, not the GPU index.
processes() {
    rows=$(nvidia-smi -q -x | awk -F '[<>]' '
        BEGIN { gpu = -1 }
        $2 ~ /^gpu id=/ { gpu++; visible = 0 }
        $2 == "processes" { visible = ($3 ~ /^[[:space:]]*$/) }
        $2 == "process_info" { pid = ""; mib = "-" }
        $2 == "pid" && $3 ~ /^[0-9]+$/ { pid = $3 }
        $2 == "used_memory" && $3 ~ /^[0-9]+ MiB$/ { mib = $3 + 0 }
        $2 == "/process_info" {
            if (pid) print "job", gpu, pid, mib
            else visible = 0
        }
        $2 == "/processes" && visible { print "gpu", gpu }
    ')
    printf '%s\n' '@fleetop:process' "$rows"
    pids=$(printf '%s\n' "$rows" | awk '$1 == "job" && !seen[$3]++ { print $3 }')
    [ -n "$pids" ] || return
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
    nvidia-smi --query-gpu="$fields$mig" --format=csv,noheader,nounits 2>&1
    status=$?
    # Older drivers reject the MIG query field with exit code 2.
    if [ "$status" = 2 ] && [ -n "$mig" ]; then
        mig=
        nvidia-smi --query-gpu="$fields" --format=csv,noheader,nounits 2>&1
        status=$?
    fi
    printf '@fleetop:gpu-status %s\n' "$status"
    if [ "$status" = 0 ]; then
        processes
        printf '%s\n' '@fleetop:conditions'
        nvidia-smi --query-gpu=index,temperature.gpu,power.draw,power.limit,fan.speed,clocks.current.sm,clocks.current.memory --format=csv,noheader,nounits
    fi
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
