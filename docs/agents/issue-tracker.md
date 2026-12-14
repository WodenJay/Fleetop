# Issue tracker: GitHub

Track issues and specs in `WodenJay/Fleetop`. Run `gh` from PowerShell
and pass `--repo WodenJay/Fleetop` to issue commands.

- Publish: `gh issue create`; use `--body-file` for multiline bodies.
- Fetch: `gh issue view`; use `gh issue list` to find issues.
- Update: use `gh issue comment`, `gh issue edit`, and `gh issue close`.
- Link work: use `gh issue create --parent` for sub-issues and
  `--blocked-by` for blockers. Verify links on GitHub.

## Pull requests as a triage surface

**PRs as a request surface: no.**

## Wayfinding

Use a `wayfinder:map` issue as the map. Link tickets as sub-issues and
record blockers as native dependencies. Pick the first open, unassigned
child with no open blockers. Assign it to yourself when you start.
Comment with the result, close the ticket, and link it from the map.
