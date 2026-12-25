if command -v nvidia-smi >/dev/null; then
        export nvidia_xml=41 nvidia_split=42
        collect nvidia "$nvidia_split" <<'NVIDIA'
fields=index,name,utilization.gpu,memory.used,memory.total
sensors=temperature.gpu,power.draw,power.limit,fan.speed,clocks.current.sm,clocks.current.memory

combined() {
    printf '%s\n' "$csv" | awk -F ', *' '
        function missing(value) {
            return value ~ /^(N\/A|\[N\/A\]|\[Not Supported\]|\[Insufficient Permissions\])$/
        }
        NF != 14 || $1 !~ /^(0|[1-9][0-9]*)$/ || !$2 || $7 !~ /^GPU-[[:xdigit:]-]+$/ ||
        ($6 != "Disabled" && $6 != "Enabled" && !missing($6)) ||
        $8 !~ /^[[:xdigit:]]+:[[:xdigit:]][[:xdigit:]]:[[:xdigit:]][[:xdigit:]]\.[0-7]$/ ||
        length($8) != 16 || seen[$1]++ || uuid[tolower($7)]++ || pci[tolower($8)]++ { exit 1 }
        {
            for (i = 3; i <= NF; i++) {
                if ((i >= 6 && i <= 8) || missing($i)) continue
                if (i == 3 || i == 10 || i == 11) {
                    if ($i !~ /^[0-9]+(\.[0-9]+)?$/ || (i == 3 && $i > 100)) exit 1
                } else if ($i !~ /^[0-9]+$/) exit 1
            }
            print $1 "," $2 "," $3 "," $4 "," $5 "," $6 "," $7
            telemetry[NR] = $1 "," $9 "," $10 "," $11 "," $12 "," $13 "," $14
        }
        END {
            print "@fleetop:conditions"
            for (i = 1; i <= NR; i++) print telemetry[i]
        }
    '
}

# The display report is not a stable API. Accept only complete physical
# devices and whole records in the known layout, including graphics jobs.
pids() {
    report=$(nvidia-smi -q -d PIDS 2>&1) || return 1
    printf '%s\n\n%s\n' "$csv" "$report" | awk '
        function require_line(pattern) {
            if (getline != 1 || $0 !~ pattern) exit 1
        }
        !inventory_done {
            if (!$0) { inventory_done = 1; next }
            split($0, f, /, */)
            uuid[tolower(f[8])] = f[7]
            devices++
            next
        }
        /^$/ { next }
        !header && /^==============NVSMI LOG==============$/ { header = 1; next }
        header && !count && /^(Timestamp|Driver Version|CUDA Version|KMD Version|CUDA UMD Version) +: .+$/ { next }
        header && !count && /^Attached GPUs +: [0-9]+$/ && $NF == devices { count = devices; next }
        count && /^GPU [^ ]+$/ {
            pci = tolower($2)
            if (!(pci in uuid) || seen[pci]++) exit 1
            gpu = uuid[pci]
            print "gpu", gpu
            found++
            require_line("^    Processes *( : None)?$")
            listed = ($NF != "None")
            if (!listed) next
            require_line("^        GPU instance ID +: N/A$")
        }
        listed && /^        GPU instance ID +: N\/A$/ {
            require_line("^        Compute instance ID +: N/A$")
            require_line("^        Process ID +: [1-9][0-9]*$")
            pid = $NF
            if (jobs[gpu,pid]++) exit 1
            require_line("^            Type +: (C|G|M|O|C[+]G|M[+]C|M[+]G|M[+]C[+]G)$")
            require_line("^            Name +: .+$")
            require_line("^            Used GPU Memory +: ([0-9]+ MiB|N/A)$")
            print "job", gpu, pid, ($NF == "MiB" ? $(NF-1) : "-")
            next
        }
        { exit 1 }
        END { if (!count || found != count) exit 1 }
    '
}

if [ "$fleetop_format" != "$nvidia_split" ] &&
    csv=$(nvidia-smi --query-gpu="$fields,mig.mode.current,uuid,pci.bus_id,$sensors" --format=csv,noheader,nounits 2>&1) &&
    sections=$(combined); then
    printf '%s\n' "$sections" '@fleetop:process'
    # MIG instances need the XML hierarchy. Recheck the mode every round.
    if [ "$fleetop_format" != "$nvidia_xml" ] &&
        printf '%s\n' "$csv" | awk -F ', *' '$6 !~ /^(Disabled|N\/A|\[N\/A\]|\[Not Supported\])$/ { exit 1 }'; then
        if jobs=$(pids); then
            printf '%s\n' "$jobs"
            exit 0
        fi
        [ "$fleetop_format" != 0 ] || echo "fleetop-format $nvidia_xml"
    fi
else
    [ -z "$fleetop_format" ] || echo "fleetop-format $nvidia_split"
    sections=
    inventory=$(nvidia-smi --query-gpu="$fields,mig.mode.current,uuid" --format=csv,noheader,nounits 2>&1)
    status=$?
    # Older drivers reject the MIG query field with exit code 2.
    if [ "$status" = 2 ]; then
        inventory=$(nvidia-smi --query-gpu="$fields,uuid" --format=csv,noheader,nounits 2>&1)
        status=$?
    fi
    [ "$inventory" = 'No devices were found' ] && exit 0
    if [ "$status" != 0 ]; then
        case "$inventory" in
            *'Permission denied'*|*'Insufficient Permissions'*) exit 126 ;;
            *'NVML'*|*'driver'*) exit 9 ;;
        esac
        exit "$status"
    fi
    printf '%s\n' "$inventory" '@fleetop:process'
fi
# XML includes graphics as well as compute jobs. Use enumeration order only
# when the UUID is absent; minor_number is a device node, not the GPU index.
# A failed query can still identify occupants. Invalidate empty results only.
xml=$(nvidia-smi -q -x 2>&1)
status=$?
if [ "$status" != 0 ]; then
    case "$xml" in
        *'Insufficient Permissions'*|*'Permission denied'*) status=denied ;;
    esac
    printf 'query-failed %s\n' "$status"
fi
printf '%s\n' "$xml" | awk -v status="$status" -F '[<>]' '
    BEGIN { ordinal = -1 }
    !inside && $2 ~ /^gpu id=/ { gpu = ++ordinal; next }
    !inside && $2 == "uuid" && $3 ~ /^GPU-/ { gpu = $3; next }
    /^[[:space:]]*<processes>[[:space:]]*$/ && !inside { inside = 1; next }
    !inside || /^[[:space:]]*$/ { next }
    /Insufficient Permissions|Permission denied/ { failed = "denied"; next }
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
        else failed = "malformed"
        pending = 0; next
    }
    /^[[:space:]]*<\/processes>[[:space:]]*$/ && !pending {
        if (!failed) print "gpu", gpu
        else print "query-failed", failed, gpu
        failed = ""; inside = 0; lists++; next
    }
    { failed = "malformed" }
    END { if (status == 0 && (ordinal < 0 || lists != ordinal + 1 || inside)) print "query-failed malformed" }
'
[ -z "$sections" ] || exit 0
printf '%s\n' '@fleetop:conditions'
if conditions=$(nvidia-smi --query-gpu="index,$sensors" --format=csv,noheader,nounits 2>&1); then
    printf '%s\n' "$conditions"
else
    status=$?
    case "$conditions" in
        *'Permission denied'*|*'Insufficient Permissions'*) status=denied ;;
    esac
    printf 'query-failed %s\n' "$status"
fi
NVIDIA
    else
        absent nvidia
    fi
