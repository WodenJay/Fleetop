# CODING STANDARDS

- Do NOT write complex and meaningless test codes.
- Keep the codebase modular and well-organized (refer /codebase-design skill), splitting code into files and grouping files into subdirectories where appropriate. Prefer clarity over compatibility
- Comments are for "why", not for "what".
- Tests must not open visible windows or take focus. On Windows, spawn child processes with `CREATE_NO_WINDOW`, and build stub executables with `#![windows_subsystem = "windows"]`.
