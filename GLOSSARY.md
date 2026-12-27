# Fleetop

Fleetop shows the state of your SSH servers. Terms here are names for talking
about it; code and UI may name things differently, given under _Code_.

**Conversation rule:** When talking to the user, wrap each glossary
term used in its Fleetop sense in double underscores, then wrap
the result in a single pair of backticks, e.g. `__server__`,
`__group__` or `__pin group__`. Leave ordinary words, literal
quotes, code, commands and file paths unchanged.

## Monitoring

**Server**:
A monitoring target identified by an alias in the SSH configuration. Two aliases
for the same computer count as separate Servers.
_Avoid_: host, machine, node
_Code_: `hosts`, `alias`; the UI says "host".

**Accelerator**:
A compute device on a Server, such as an NVIDIA or AMD GPU, a Huawei Ascend
NPU, or a Google TPU. A Server can have several kinds of Accelerators.
_Avoid_: GPU as a catch-all for all kinds of Accelerators

**User**:
A person on a Server, known by their login name. The same name on different
Servers is the same User.
_Avoid_: account, owner
_Code_: `user`, `Allocation::user`; your own login is `ssh_user`, UI "You".

**Snapshot**:
The readings from one Server at one sampling time. A Snapshot can be incomplete
if some readings were unavailable.

**Lazy stream**:
A monitoring mode in which Servers continue sampling but defer sending readings
until the GUI or CLI needs them. Availability alerts remain active even when
both clients are closed.

**Occupancy**:
Whether an Accelerator is free, taken or unknown. Free requires a complete
process list, no non-ignored processes and no positive utilization reading.

**Availability alert**:
A one-time reminder that a Server has met the requested conditions for free
Accelerators in two consecutive live Snapshots.

**Ignore rule**:
A rule for one Server that matches a User and an exact command, including its
arguments. Matching processes do not count toward Occupancy or per-User usage;
measured utilization and total memory use stay unchanged.

## Organization

**Group**:
A named collection of Servers. A Server keeps its Group when it moves into the
Pin group or becomes unreachable.

**Pin group**:
The "Pinned" group at the top, holding the servers the user chose to keep first.
_Avoid_: pin or pinned on their own
_Code_: `PINNED`, `pins`; UI "Pinned", "Pin to top".

## Application

**Daemon**:
The part of Fleetop that keeps monitoring Servers and handling Availability
alerts even when both the GUI and CLI are closed.

**Background**:
The state in which the Daemon is running with no Main window or Peek showing.
_Avoid_: idle, minimized

## Desktop interaction

**Main window**:
The ordinary Fleetop window that you can move and resize, shown and hidden by Toggle.
Whenever it is shown, it comes to the front and receives focus, then follows
normal window stacking order.
_Avoid_: app window, toggle window

**Toggle**:
The shortcut action that hides the Main window when it has focus and brings it
to the front otherwise.
_Code_: `ShortcutMode::Toggle`

**Peek**:
Fleetop springing out of the top of the screen while the shortcut is held, and
going back when any key of the shortcut is released.
_Avoid_: hold mode, preview, popup
_Code_: `peek`, `ShortcutMode::Hold`; UI "Hold to peek".

**Peek window**:
The window that shows a Peek, the counterpart of the Main window. It cannot be
moved or resized.
_Avoid_: stage, overlay
_Code_: `Stage`, `stage`

**Keep peek**:
Pressing the shortcut's main key again while a Peek is going back, its modifiers
held all along, to bring up the Main window instead.
_Avoid_: pin, pop out, dock
_Code_: `keep`

**Tile**:
A compact state with the title bar folded away, leaving a one-line summary and
the server grid. It is remembered, and both the Main window and the Peek use it.
_Avoid_: pin, compact mode
_Code_: `layout.tile`, `toggle_tile`; UI "Pin as tile".
