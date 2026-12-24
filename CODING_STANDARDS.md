# CODING STANDARDS

- Do NOT write complex and meaningless test codes.
- Keep the codebase modular and well-organized (refer /codebase-design skill), splitting code into files and grouping files into subdirectories where appropriate. Prefer clarity over compatibility
- Comments are for "why", not for "what".
- Keep developer-facing explanations, implementation details, and technical caveats out of the UI. User-facing text must serve a clear user need.
- Tests must not open visible windows or take focus. On Windows, spawn child processes with `CREATE_NO_WINDOW`, and build stub executables with `#![windows_subsystem = "windows"]`.
- Use the `<module>/mod.rs` layout for Rust modules with submodules instead of the `<module>.rs` + `<module>/` layout.
- Always clean up all test-created resources (e.g., files, directories, registry entries, and temporary processes) and restore any modified system state after testing, even if tests fail or are interrupted.
