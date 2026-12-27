# Issue tracker: GitHub

Track issues and specs in `WodenJay/Fleetop`. Run `gh` from PowerShell
and pass `--repo WodenJay/Fleetop` to issue commands.

- Publish: `gh issue create`; use `--body-file` for multiline bodies.
- Fetch: `gh issue view`; use `gh issue list` to find issues.
- Update: use `gh issue edit`. Post the reason with `gh issue comment`
  before `gh issue close`. On an already closed issue, `gh issue close
  --comment` silently drops the comment.
- Link new issues: use `gh issue create --parent <parent>` for sub-issues
  and `--blocked-by <blocker>` for native dependencies.
- Link existing issues: use `gh issue edit <parent> --add-sub-issue <child>`
  and `gh issue edit <child> --add-blocked-by <blocker>`. Verify links on GitHub.
- Count open blockers with
  `gh api repos/WodenJay/Fleetop/issues/<n> --jq .issue_dependencies_summary.blocked_by`.
  A count of zero means the issue is unblocked, even if it has closed blockers.

## Pull requests as a triage surface

**PRs as a request surface: no.**

## Wayfinding

Label the map `wayfinder:map`. Create its tickets as sub-issues, each with
exactly one label: `wayfinder:research`, `wayfinder:prototype`,
`wayfinder:grilling`, or `wayfinder:task`. Keep triage labels off the map
and its tickets. Add native dependencies once all tickets have numbers.

1. Unless the user names a ticket, pick the first open, unassigned child
   in map order with no open blockers.
2. Claim it before starting work: `gh issue edit <n> --add-assignee '@me'`.
3. Comment with the result, close the ticket, then add a summary and a link
   under `## Decisions so far` in the map.
