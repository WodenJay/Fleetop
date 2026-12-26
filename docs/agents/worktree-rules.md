# Worktree Rules

## Branches and setup

- Use a worktree for a new branch. Never use `git switch`.
- Create new worktrees under `.worktrees/` in the main checkout.
- Read project-local skills and their references from the main checkout's `.pi/skills/`. Keep source edits and builds in the worktree.

## Windows checks

Run Cargo and UI checks from the worktree root through `pwsh -File scripts/cargo-worktree.ps1 <cargo args | ui-smoke [options]>`.

- Use the default shared target during development.
- For final integration checks, put `-Isolated` before the command, e.g. `pwsh -File scripts/cargo-worktree.ps1 -Isolated test --workspace`.
- After `ui-smoke`, inspect the screenshots under the worktree's `target/ui-smoke/`.

If sccache reports `os error 206`, check `sccache --version`. Version 0.23.0 uses response files for long Rust commands. Short directories alone do not keep GPUI builds below the Windows limit.

## Windows cleanup

Before removing a worktree, run `pwsh -File scripts/cargo-worktree.ps1 -Isolated clean` from its root. This also removes its intermediate files under `target/<8-digit hex ID>/` in the main checkout. Avoid running `cargo clean` in the main checkout while worktrees are building: it clears all of those directories.
