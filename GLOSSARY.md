# Fleetop

Fleetop shows the state of your SSH servers. Terms here are names for talking
about it; code and UI may name things differently, given under _Code_.

## Language

**Server**:
An entry in `~/.ssh/config` that Fleetop monitors and shows as a card.
_Avoid_: host, machine, node
_Code_: `Host`, `hosts`, `alias`; the UI says "host".

**Accelerator**:
A compute device on a Server, such as an NVIDIA or AMD GPU, a Huawei Ascend
NPU, or a Google TPU. A Server can have several kinds of Accelerators.
_Avoid_: GPU as a catch-all for all kinds of Accelerators

**User**:
A person on a Server, known by their login name. The same name on different
Servers is the same User.
_Avoid_: account, owner
_Code_: `user`, `Allocation::user`; your own login is `ssh_user`, UI "You".

**Pin group**:
The "Pinned" group at the top, holding the servers the user chose to keep first.
_Avoid_: pin or pinned on their own
_Code_: `PINNED`, `pins`; UI "Pinned", "Pin to top".

**Main window**:
The ordinary Fleetop window that you can move and resize, shown and hidden by Toggle.
Whenever it is shown, it comes to the front and receives focus, then follows
normal window stacking order.
_Avoid_: app window, toggle window

**Toggle**:
Pressing the shortcut to show or hide the Main window.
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

**Background**:
Fleetop running with the Main window hidden and no Peek showing.
_Avoid_: idle, minimized
