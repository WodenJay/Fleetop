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

# Store repeated state once, with numeric observations in bounded chunks.
# Replace process IDs with per-template ordinals and keep only argv digests.
function archive(    i,s,f,n,section,key,state,point,vendor,jobs,id,devices,cpu,dt,di,total,idle,k,idx,stat,job,values,sensor) {
    if (full) return
    if (!count) gap_start = at
    cpu = "-"
    for (i = 1; i <= size; i++) {
        s = row[latest,i]
        if (s ~ /^(t |cpu[0-9]+ |args )/) continue
        if (s ~ /^@fleetop:source /) {
            vendor = substr(s,17)
            section = "inventory"
        } else if (s ~ /^@fleetop:gpu-status /) section = ""
        else if (s == "@fleetop:process") section = "jobs"
        else if (s == "@fleetop:conditions") section = "conditions"
        else if (s == "@fleetop:system") { section = "system"; continue }
        else if (s ~ /^cpu /) {
            split(s,f)
            total = f[2]; idle = f[3]
            dt = total - prior_total; di = idle - prior_idle
            if (prior_total && dt > 0 && di >= 0 && di <= dt)
                cpu = int(100 * (dt-di) / dt + 0.5)
            continue
        } else if (s == "@fleetop:end") section = ""
        else if (section == "inventory") {
            n = split(s,f,",")
            if (n >= 5 && n <= 7) {
                gsub(/^ +| +$/, "", f[1])
                key = vendor SUBSEP f[1]
                idx[++devices] = key
                values[key] = f[3] "," f[4]
                s = f[1] "," f[2] ",-,-," f[5]
                if (n >= 6) s = s "," f[6]
                if (n >= 7) s = s "," f[7]
            }
        } else if (section == "conditions") {
            if (s ~ /^(inventory-failed|query-failed) /) state = state s "\n"
            if (split(s,f,",") >= 3) {
                gsub(/^ +| +$/, "", f[1])
                sensor[vendor,f[1]] = f[2] "," f[3]
            }
            continue
        } else if (s ~ /^job /) {
            split(s,f)
            if (!(f[3] in job)) job[f[3]] = ++jobs
            s = "job " f[2] " " job[f[3]] " -"
        } else if (s ~ /^(ps|digest) /) {
            split(s,f)
            if (!(f[2] in job)) continue
            s = f[1] " " job[f[2]] " " f[3] (f[1]=="ps" ? " - -" : "")
        } else if (section == "system") continue
        state = state s "\n"
    }
    prior_total = total
    prior_idle = idle
    point = sprintf("%.0f %s",at,cpu)
    for (i = 1; i <= devices; i++) {
        key = idx[i]
        stat = values[key] "," sensor[key]
        gsub(/[ \t]/,"",stat)
        point = point " " stat
    }
    point = point "\n"
    if (state != last_state || points >= 360 || length(block) > 16384) {
        if (chunks >= 8192 || stored + length(state) > 2097152) { full=1; return }
        if (chunks) data[chunks] = block
        chunks++
        last_state = state
        block = "@fleetop:state\n" state "@fleetop:points\n"
        stored += length(block)
        points = 0
    }
    stored += length(point)
    if (stored > 2097152) { full=1; return }
    # The next sample must survive to close this observation interval.
    gap_start = at
    block = block point
    points++
}

function sync_history(ticket, now,    i) {
    if (chunks || full) printf "@fleetop:history %s %.0f\n",ticket,now
    if (chunks) {
        data[chunks] = block
        for (i=1; i<=chunks; i++) {
            printf "%s", data[i]
            delete data[i]
        }
    }
    if (full) printf "@fleetop:truncated %.0f %.0f\n",gap_start,at
    chunks = stored = points = full = prior_total = prior_idle = 0
    block = last_state = ""
}

# The adjacent sample also supplies
# per-core and per-PID counters, never command lines or process names.
function remember(    i, line, fields, inventory, slot) {
    archive()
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
        if (line ~ /^t /) {
            split(line, fields)
            base[++bases] = "t " fields[2] " - " fields[4] " " fields[5] " -"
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
        if (row[latest,i] !~ /^digest /) print row[latest, i]
        delete row[latest, i]
    }
    size = count = 0
    fflush()
    if (ticket != "") sync_history(ticket, now)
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
