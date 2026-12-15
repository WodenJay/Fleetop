use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

pub fn aliases(home: &Path) -> Vec<String> {
    let mut inventory = Inventory {
        home,
        files: HashSet::new(),
        aliases: Vec::new(),
    };
    inventory.read(&home.join(".ssh/config"));
    inventory.aliases
}

struct Inventory<'a> {
    home: &'a Path,
    files: HashSet<PathBuf>,
    aliases: Vec<String>,
}

impl Inventory<'_> {
    fn read(&mut self, path: &Path) {
        let Ok(path) = path.canonicalize() else {
            return;
        };
        if !path.is_file() || !self.files.insert(path.clone()) {
            return;
        }
        let Ok(config) = fs::read_to_string(path) else {
            return;
        };
        for line in config.trim_start_matches('\u{feff}').lines().map(str::trim) {
            let Some((key, args)) = line.split_once([' ', '\t', '=']) else {
                continue;
            };
            let args = args.trim_start().trim_start_matches('=');
            if key.eq_ignore_ascii_case("Host") {
                for alias in shlex::split(args).unwrap_or_default() {
                    if !alias.is_empty()
                        && !alias.starts_with(['!', '-'])
                        && !alias.contains(['*', '?'])
                        && !self.aliases.contains(&alias)
                    {
                        self.aliases.push(alias);
                    }
                }
            } else if key.eq_ignore_ascii_case("Include") {
                for pattern in shlex::split(&args.replace('\\', "/")).unwrap_or_default() {
                    // OpenSSH resolves relative user includes from ~/.ssh, even in nested files.
                    let pattern = match pattern.strip_prefix("~/") {
                        Some(rest) => self.home.join(rest),
                        None => self.home.join(".ssh").join(pattern),
                    };
                    if let Ok(paths) = glob::glob(&pattern.to_string_lossy()) {
                        for file in paths.flatten() {
                            self.read(&file);
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aliases_include_nested_files_and_keep_logins_to_one_machine_distinct() {
        let home = tempfile::tempdir().unwrap();
        let ssh = home.path().join(".ssh");
        fs::create_dir_all(ssh.join("lab hosts")).unwrap();
        fs::write(
            ssh.join("config"),
            "Include \"lab hosts/*.conf\"\nHost * !private gpu-?\nHost train # duplicate\n",
        )
        .unwrap();
        fs::write(
            ssh.join("lab hosts/a.conf"),
            "hOSt = train eval\n HostName same.example\n Include ~/.ssh/more\n",
        )
        .unwrap();
        fs::write(ssh.join("more"), "Host=desk\nInclude config\n").unwrap();
        assert_eq!(aliases(home.path()), ["train", "eval", "desk"]);
    }
}
