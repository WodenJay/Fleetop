# Fleetop

## Development Rules

- Follow `CODING_STANDARDS.md` when writing code.
- Before creating or switching branches or working with worktrees, read `docs/agents/worktree-rules.md`.
- Follow /caveman-commit skill for commit messages.
- Before completing a Rust task, run `cargo fmt --all` and `cargo clippy --all-targets --all-features -- -D warnings`.
- Test Windows locally. Test Linux and macOS only in GitHub Actions, never in local WSL or VMs.
- For Windows UI checks in the main checkout, run `scripts/ui-smoke.ps1`. Inspect screenshots under `target/ui-smoke/`.
- To publish a committed version bump, use `bash scripts/release.sh vX.Y.Z < notes.md` (Markdown bullets). It waits for Desktop CI before tagging.
- For agents: do NOT change or create `README.md`.
- Add or change a `GLOSSARY.md` term only after discussing it with the user and getting their explicit approval.
- CLI commands, arguments, validation, and help: see `docs/agents/cli-help-design.md`.

## Agent skills

- Feature design and domain terminology: see `docs/agents/domain.md`.
- Issue tracker: GitHub Issues in `WodenJay/Fleetop`. See `docs/agents/issue-tracker.md`.
- Triage labels: Use the default triage labels. See `docs/agents/triage-labels.md`.
