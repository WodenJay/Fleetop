if command -v npu-smi >/dev/null; then
        collect ascend <<'ASCEND'
report=$(npu-smi info 2>&1) || case "$report" in
    *'Permission denied'*) exit 126 ;;
    *) exit 1 ;;
esac
printf '%s\n' "$report" | awk -F '|' '
    function readings(row, labels,    i, n, fields) {
        gsub(/ *\/ */, "/", row)
        n = split(row, fields, " ")
        for (i = 1; i <= n; i++) value[labels[i]] = fields[i]
    }
    function capacity(pair,    m) {
        if (pair !~ /^[0-9]+\/[0-9]+$/) return ""
        split(pair, m, "/")
        if (m[2] > 0 && m[1] <= m[2]) return m[1] "," m[2]
        return ""
    }
    /Permission denied|Access restricted/ { denied = 1; partial = 1; next }
    /^[+| =-]*$/ { next }
    !/^ *\|.*\| *$/ { partial = 1; next }
    {
        for (i = 2; i < NF; i++) {
            gsub(/^ +| +$/, "", $i)
            gsub(/ +/, " ", $i)
        }
    }
    $2 ~ /^npu-smi / { next }
    $2 == "NPU Name" { split($4, health, " "); next }
    $2 ~ /^Chip( Device| Phy-ID)?$/ {
        card_power = ($2 == "Chip Phy-ID")
        split($4, labels, " ")
        next
    }
    !jobs && !pending && $2 ~ /^[0-9]+ / {
        model = $2
        sub(/^[0-9]+ /, "", model)
        split($2, name, " ")
        delete value
        readings($4, health)
        pending = 1
        next
    }
    pending && $2 ~ /^[0-9]+( [0-9]+| -)?$/ {
        pending = 0
        if (tolower(model) ~ /^(mcu|vnpu)/) next
        split($2, chip, " ")
        id = name[1] ":" chip[1]
        card[id] = name[1]
        count[name[1]]++
        readings($4, labels)
        temp[id] = value["Temp(C)"]
        # Phy-ID rows share one board reading, not independent chip power.
        if (value["Power(W)"] ~ /^[0-9]+([.][0-9]+)?$/ && !(name[1] in powered)) {
            powered[name[1]] = id
            power[id] = value["Power(W)"]
        }
        util = ("AICore(%)" in value) ? value["AICore(%)"] : "-"
        memory = capacity(value["HBM-Usage(MB)"])
        if (!memory) memory = capacity(value["Memory-Usage(MB)"])
        print id "," model "," util "," (memory ? memory : "-,-")
        next
    }
    $2 == "NPU Chip" && $3 == "Process id" {
        print "@fleetop:process"
        jobs = 1
        mib = ($5 == "Process memory(MB)")
        next
    }
    jobs && $2 ~ /^[0-9]+ [0-9]+$/ && $3 ~ /^[0-9]+$/ {
        sub(/ /, ":", $2)
        if (!($2 in card)) { partial = 1; next }
        occupied[$2] = 1
        reported[card[$2]] = 1
        print "job", $2, $3, (mib && $5 ~ /^[0-9]+$/ ? $5 : "-")
        next
    }
    jobs && NF == 3 && $2 ~ /^No running processes found in NPU [0-9]+$/ {
        split($2, words, " ")
        empty[words[7]] = 1
        next
    }
    { partial = 1 }
    END {
        if (!length(card)) exit (denied ? 126 : 65)
        if (!jobs) print "@fleetop:process"
        for (n in count) if (empty[n] == reported[n]) partial = 1
        if (partial || pending) print "query-failed", (denied ? "denied" : "malformed")
        else for (id in card) if (occupied[id] || empty[card[id]]) print "gpu", id
        print "@fleetop:conditions"
        for (id in card) print id "," temp[id] "," (card_power || count[card[id]] == 1 ? power[id] : "-")
    }
'
ASCEND
    else
        absent ascend
    fi
