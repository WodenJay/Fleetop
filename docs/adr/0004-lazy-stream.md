---
status: accepted
---

# Lazy stream defers transmission while sampling continues

The [Daemon keeps monitoring after clients exit](0003-one-daemon-two-clients.md),
but sending every Snapshot over SSH wastes bandwidth when nobody is looking.
Lazy stream keeps the SSH connection open and sampling at the usual cadence.
This saves bandwidth while preserving the latest readings for clients without
requiring another SSH login or a wait for the next sampling round.

## When readings travel

Lazy stream is on by default. Turning it off in Settings restores continuous
full streaming, even when both clients are closed.

With Lazy stream enabled, the Daemon pauses routine Snapshot transfers when
the last client exits. The Daemon still receives the readings needed to
evaluate Availability alerts at the usual cadence.

When the GUI or CLI (including the TUI) starts, the Daemon requests the
latest readings in parallel with client startup and resumes full streaming.
Clients share the stream until the last one exits, regardless of window
visibility or focus.

## Consequences

All entry points can incur network latency, including a direct CLI query or a
short Peek. This avoids continuously sending data for every possible first
view. A deferred Snapshot retains its age: receiving it now does not make it
new. The usual freshness rules still apply, including `--fresh`.

The Server continues to bear the cost of sampling. When streaming resumes,
clients see current CPU rates and continuous recent trends without replaying
missed Snapshots. Fleetop creates no remote cache files and requires no
changes to the [Server setup](0002-ssh-only-accelerator-monitoring.md).
