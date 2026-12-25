export LC_ALL=C

# mawk normally waits for a full input buffer, even on a pipe.
case $(awk -W version </dev/null 2>&1) in
    *mawk*) set -- -W interactive ;;
    *) set -- ;;
esac

# Merge controls and samples without a file or another SSH channel. A short
# control write is atomic, but can land inside a long, printable sample row.
{
    IFS= read -r command || exit
    printf '\001%s\n' "$command"
    sample </dev/null &
    sampler=$!
    while IFS= read -r command; do
        printf '\001%s\n' "$command" || break
    done
    kill "$sampler" 2>/dev/null
    printf '\001quit\n'
} | awk "$@" '
function uptime(    line) {
    if ((getline line < "/proc/uptime") != 1) exit 1
    close("/proc/uptime")
    return int(line * 1000 + 0.5)
}

# On replacement keep only chart inputs. The adjacent sample also supplies
# per-core and per-PID counters, never command lines or process names.
function remember(    i, line, fields, inventory, slot) {
    slot = count % 7
    times[slot] = at
    chart[slot] = ""
    for (i = 1; i <= bases; i++) delete base[i]
    bases = 0
    for (i = 1; i <= size; i++) {
        line = row[latest, i]
        if (line ~ /^@fleetop:source /) inventory = 1
        if (inventory || line ~ /^(cpu |@fleetop:system$)/)
            chart[slot] = chart[slot] line "\n"
        if (line ~ /^@fleetop:gpu-status /) inventory = 0
        if (line ~ /^(cpu[0-9]+|clock) /) base[++bases] = line
        if (line ~ /^task /) {
            split(line, fields)
            base[++bases] = "task " fields[2] " - " fields[4] " " fields[5] " " fields[6] " -"
        }
        delete row[latest, i]
    }
    count++
}

function send_latest(ticket,    i, j, slot, now) {
    if (!size) return
    if (ticket != "") {
        now = uptime()
        # Include a leading counter for the first point in the 60s window.
        for (i = count > 7 ? count - 7 : 0; i < count; i++) {
            slot = i % 7
            printf "@fleetop:trend %s %.0f\n@fleetop:gpu\n%s", ticket, now - times[slot], chart[slot]
            if (i == count - 1)
                for (j = 1; j <= bases; j++) print base[j]
            print "@fleetop:end"
        }
        printf "@fleetop:deferred %s %.0f\n", ticket, now - at
    }
    for (i = 1; i <= size; i++) {
        print row[latest, i]
        delete row[latest, i]
    }
    size = count = 0
    fflush()
}

index($0, "\001") {
    pos = index($0, "\001")
    prefix = prefix substr($0, 1, pos - 1)
    command = substr($0, pos + 1)
    if (command == "quit") exit
    if (command == "stalled") {
        print "@fleetop:stalled"
        fflush()
        exit
    }
    active = substr(command, 1, 1) == "+"
    if (active) {
        ticket = substr(command, 2)
        send_latest(ticket)
        print "@fleetop:ready " ticket
        fflush()
    }
    next
}
{
    line = prefix $0
    prefix = ""
    if (sub(/\002$/, "", line)) {
        part[++parts] = line
        next
    }
    if (parts) {
        part[++parts] = line
        # Join pairwise so unusually long command lines stay cheap to rebuild.
        while (parts > 1) {
            for (i = 1; i < parts; i += 2)
                part[(i + 1) / 2] = part[i] part[i + 1]
            if (parts % 2) part[(parts + 1) / 2] = part[parts]
            parts = int((parts + 1) / 2)
        }
        line = part[1]
        delete part
        parts = 0
    }
    row[1 - latest, ++length_in] = line
    if (line != "@fleetop:end") next
    if (size) remember()
    latest = 1 - latest
    size = length_in
    length_in = 0
    if (active) send_latest("")
    else at = uptime()
}
'
