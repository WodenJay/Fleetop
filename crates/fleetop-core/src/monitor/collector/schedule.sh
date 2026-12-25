sample() {
    export fleetop_nvidia=auto
    while :; do
        # Slow rounds never overlap. A stalled round must fail even when SSH
        # is intentionally quiet, so the watchdog runs beside the collector.
        sleep "$interval" &
        tick=$!
        timeout -s KILL 15 sh -c "$round" | awk '
            # Remember unsupported query formats only for this connection.
            /^nvidia-compat xml$/ { mode = 41; next }
            /^nvidia-compat split$/ { mode = 42; next }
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
        case $? in
            0) ;;
            41) fleetop_nvidia=xml ;;
            42) fleetop_nvidia=split ;;
            *) break ;;
        esac
        wait "$tick" || break
    done
    printf '\001stalled\n'
}
