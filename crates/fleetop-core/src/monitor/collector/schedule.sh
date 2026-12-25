sample() {
    # Exit codes 40–49 carry the probe's format choice between rounds
    # without a remote file. Reconnects may see a different driver.
    export fleetop_format=0
    while :; do
        # Slow rounds never overlap. A stalled round must fail even when SSH
        # is intentionally quiet, so the watchdog runs beside the collector.
        sleep "$interval" &
        tick=$!
        timeout -s KILL 15 sh -c "$round" | awk '
            /^fleetop-format 4[0-9]$/ { mode = $2; next }
            {
                # Interactive mawk grows its input buffer on every long line.
                # Keep records short without limiting the sample or argv size.
                for (i = 1; i + 2048 <= length($0); i += 2048)
                    printf "%s\002\n", substr($0, i, 2048)
                print substr($0, i)
                complete = ($0 == "@fleetop:end")
            }
            END { exit (complete ? mode + 0 : 1) }
        '
        status=$?
        case "$status" in
            0) ;;
            4[0-9]) fleetop_format=$status ;;
            *) break ;;
        esac
        wait "$tick" || break
    done
    printf '\001stalled\n'
}
