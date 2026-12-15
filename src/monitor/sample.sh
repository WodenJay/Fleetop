export LC_ALL=C
fields=index,name,utilization.gpu,memory.used,memory.total
mig=,mig.mode.current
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
