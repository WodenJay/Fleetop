# Fleetop

## Development Rules

- Follow `CODING_STANDARDS.md` when writing code.
- Use a worktree if you need to create a branch. Save the worktree branch to ./.worktrees. Ask user before using worktrees. Never use `git switch`.
- Follow /caveman-commit skill for commit messages.
- Before completing a Rust task, run `cargo fmt --all` and `cargo clippy --all-targets --all-features -- -D warnings`.
- In Windows worktrees, run Cargo and UI checks through `pwsh -File scripts/cargo-worktree.ps1 <cargo args | ui-smoke [options]>`. Use the shared target by default. For final integration checks, put `-Isolated` before the command.
- Test Windows locally. Test Linux and macOS only in GitHub Actions, never in local WSL or VMs.
- For Windows UI checks, run `scripts/ui-smoke.ps1` directly in the main checkout or use the worktree wrapper above. Inspect screenshots under `target/ui-smoke/`.
- To publish a committed version bump, use `bash scripts/release.sh vX.Y.Z < notes.md` (Markdown bullets). It waits for Desktop CI before tagging.
- For agents: do NOT change or create `README.md`.
- Add or change a `GLOSSARY.md` term only after discussing it with the user and getting their explicit approval.

## Agent skills

- Feature design and domain terminology: see `docs/agents/domain.md`.
- Issue tracker: GitHub Issues in `WodenJay/Fleetop`. See `docs/agents/issue-tracker.md`.
- Triage labels: Use the default triage labels. See `docs/agents/triage-labels.md`.
