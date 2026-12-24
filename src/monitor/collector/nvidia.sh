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
