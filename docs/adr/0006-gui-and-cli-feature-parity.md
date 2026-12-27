---
status: accepted
---

# Feature parity between the GUI and CLI

People should be able to choose either client without giving up a capability
that makes sense in both. A new or changed feature that fits both clients is
complete only when both support it. This applies to every action the feature
provides, not just to the information it displays.

The [GUI and CLI share the same core](0003-one-daemon-two-clients.md). They
must produce the same results and apply the same rules, but each uses the
interaction that fits its interface.

## Consequences

Consider both clients during design, implementation, testing and review. If a
capability belongs to only one client, explain why in the change. Window
transparency belongs to the GUI and JSON output to the CLI. Implementation
cost or a plan to add the other client later is not an exception.
