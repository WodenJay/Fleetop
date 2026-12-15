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
    printf '%s\n' '@fleetop:end' || exit
    sleep 1
done
