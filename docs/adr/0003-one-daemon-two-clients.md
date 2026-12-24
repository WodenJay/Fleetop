---
status: accepted
---

# One resident Daemon serves the GUI and CLI

Fleetop runs one Daemon per operating system user on a computer. The GUI and
CLI are independent clients. Either can start the Daemon if it is absent, and
both use local IPC to query it, subscribe to updates and request actions.
Neither client needs the other installed or running.

`fleetop-core` implements all monitoring capabilities, including Accelerator
occupancy, statistics, retries and alerts, without depending on GPUI. The
Daemon runs this logic and owns the shared settings, live state and tasks.
Only the Daemon opens monitoring SSH connections and runs collectors: at
most one of each per SSH alias. Both clients use the same results.

Each client provides its own way to interact with these capabilities.
`fleetop-gui` presents the Main window and Peek. `fleetop-cli` handles commands,
terminal and JSON output, and exit codes. The desktop tray and global shortcuts
belong to the Daemon so it can open the GUI on demand without keeping GPUI in
memory.

Closing a client ends its interaction, not the work the Daemon owns. Even
with no clients, the Daemon continues monitoring and delivering alerts until
explicitly stopped. This keeps background work independent of which client
started it and lets the GUI release its resources when closed.
