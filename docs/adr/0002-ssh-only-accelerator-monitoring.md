---
status: accepted
---

# Monitor Accelerators over SSH with what the Server already has

Fleetop uses the same SSH login for every Accelerator on a Server. It reads
existing vendor tools and Linux system interfaces, so monitoring requires no
agent installation, privilege escalation, Server configuration changes or
cloud credentials.

## Consequences

The tools and permissions on each Server determine what Fleetop can show.
For example, a TPU VM can expose its chips through Linux even when no tool
reports their utilization. A failed query for one vendor must not hide the
others or interrupt system monitoring.

An idle TPU can stop reporting utilization when its workload exits. Fleetop
therefore treats a confirmed absence of processes as sufficient evidence of
availability unless utilization is positive. An incomplete view of processes
cannot establish that an Accelerator is free, even at zero utilization.
