sample() {
    # Reconnects may see a different driver. Only the query format survives
    # between rounds, passed back by the segmenter without a remote file.
    export fleetop_nvidia=auto
    xml=41 split=42
    while :; do
        # Slow rounds never overlap. A stalled round must fail even when SSH
        # is intentionally quiet, so the watchdog runs beside the collector.
        sleep "$interval" &
        tick=$!
        timeout -s KILL 15 sh -c "$round" | awk -v xml="$xml" -v split_mode="$split" '
            /^nvidia-compat xml$/ { mode = xml; next }
            /^nvidia-compat split$/ { mode = split_mode; next }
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
            "$xml") fleetop_nvidia=xml ;;
            "$split") fleetop_nvidia=split ;;
            *) break ;;
        esac
        wait "$tick" || break
    done
    printf '\001stalled\n'
}
