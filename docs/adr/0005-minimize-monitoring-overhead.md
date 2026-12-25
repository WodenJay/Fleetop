---
status: accepted
---

# Minimize monitoring overhead on Servers

Fleetop shares each Server with the workloads it observes, even when
[Lazy stream pauses transmission](0004-lazy-stream.md). Reduce the work per
sample rather than sampling less often, losing detail or accuracy, or delaying
Availability alerts.

## Consequences

Query only the readings Fleetop needs and share them across features. Prefer
short-lived access to Accelerators: keeping a driver handle open between
samples can interfere with power management or device resets. Justify any
extra resident processes or retained data against the work they save, within
[the existing SSH setup](0002-ssh-only-accelerator-monitoring.md).

When adding or changing collection, compare Server CPU time, peak and resident
memory, network traffic and device wakeups where observable. Check both active
viewing and monitoring without clients. A reduction in transmitted bytes alone
does not establish that the Server did less work.
