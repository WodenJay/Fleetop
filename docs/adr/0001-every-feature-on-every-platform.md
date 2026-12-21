---
status: accepted
---

# Every feature on every platform

Fleetop ships on Windows, macOS and Linux, and every user-facing feature, new or
changed, works on all three before it counts as done. A feature never ships on one
platform with the others to follow, so the three never drift apart.

The only exception is a feature the platform itself forbids, and the UI must then
say so rather than offer something that silently does nothing. Wayland is the
example: it gives apps no global shortcuts, so Fleetop reports "Global shortcuts
are unavailable on Wayland" and has no shortcut Toggle or Peek there. Being hard
to build on a platform is not an exception.
