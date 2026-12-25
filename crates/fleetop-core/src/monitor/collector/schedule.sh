sample() {
    while :; do
        # Slow rounds never overlap. A stalled round must fail even when SSH
        # is intentionally quiet, so the watchdog runs beside the collector.
        sleep "$interval" &
        tick=$!
        timeout -s KILL 15 sh -c "$round" | awk '
            {
                # Interactive mawk grows its input buffer on every long line.
                # Keep records short without limiting the sample or argv size.
                for (i = 1; i + 2048 <= length($0); i += 2048)
                    printf "%s\002\n", substr($0, i, 2048)
                print substr($0, i)
                complete = ($0 == "@fleetop:end")
            }
            END { if (!complete) exit 1 }
        ' || break
        wait "$tick" || break
    done
    printf '\001stalled\n'
}
