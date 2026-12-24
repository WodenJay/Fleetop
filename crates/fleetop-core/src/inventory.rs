use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

pub(crate) fn current<T: Default + serde::de::DeserializeOwned>()
-> std::io::Result<(Vec<String>, T)> {
    let (aliases, _, settings) = open()?;
    Ok((aliases, settings))
}

pub(crate) fn open<T: Default + serde::de::DeserializeOwned>()
-> std::io::Result<(Vec<String>, crate::settings::SettingsFile, T)> {
    use crate::settings;
    let (aliases, path) = if let Some(home) = std::env::var_os("FLEETOP_HOME") {
        let home = PathBuf::from(home);
        (
            aliases(Some(&home), Some(&home.join("system"))),
            home.join("Fleetop/layout.json"),
        )
    } else {
        (
            discover(),
            settings::path().ok_or_else(|| std::io::Error::other("No settings directory"))?,
        )
    };
    let (file, settings) = settings::SettingsFile::open(&path).map_err(|e| {
        std::io::Error::other(format!("Cannot load settings from {}: {e}", path.display()))
    })?;
    Ok((aliases, file, settings))
}

pub fn discover() -> Vec<String> {
    #[cfg(windows)]
    let system = std::env::var_os("ProgramData").map(|dir| PathBuf::from(dir).join("ssh"));
    #[cfg(not(windows))]
    let system = Some(PathBuf::from("/etc/ssh"));
    aliases(std::env::home_dir().as_deref(), system.as_deref())
}

pub fn aliases(home: Option<&Path>, system: Option<&Path>) -> Vec<String> {
    let mut inventory = Inventory {
        home,
        files: HashSet::new(),
        aliases: Vec::new(),
    };
    if let Some(home) = home {
        let base = home.join(".ssh");
        inventory.read(&base.join("config"), &base);
    }
    if let Some(base) = system {
        inventory.files.clear();
        inventory.read(&base.join("ssh_config"), base);
    }
    inventory.aliases
}

struct Inventory<'a> {
    home: Option<&'a Path>,
    files: HashSet<PathBuf>,
    aliases: Vec<String>,
}

fn expand_env(mut pattern: &str) -> Option<String> {
    let mut path = String::new();
    while let Some((prefix, variable)) = pattern.split_once("${") {
        let (key, rest) = variable.split_once('}')?;
        path.push_str(prefix);
        path.push_str(&std::env::var(key).ok()?);
        pattern = rest;
    }
    path.push_str(pattern);
    Some(path)
}

impl Inventory<'_> {
    fn read(&mut self, path: &Path, base: &Path) {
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
                    let Some(pattern) = expand_env(&pattern) else {
                        continue;
                    };
                    // Nested includes keep the root configuration's base directory.
                    let pattern = match (pattern.strip_prefix("~/"), self.home) {
                        (Some(rest), Some(home)) => home.join(rest),
                        (Some(_), None) => continue,
                        _ => base.join(pattern),
                    };
                    if let Ok(paths) = glob::glob(&pattern.to_string_lossy()) {
                        for file in paths.flatten() {
                            self.read(&file, base);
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
    fn include_expands_environment_before_globbing() {
        let root = tempfile::tempdir().unwrap();
        fs::write(
            root.path().join("ssh_config"),
            "Include ${CARGO_PKG_NAME}-*.conf",
        )
        .unwrap();
        fs::write(
            root.path()
                .join(concat!(env!("CARGO_PKG_NAME"), "-lab.conf")),
            "Host gpu",
        )
        .unwrap();
        assert_eq!(aliases(None, Some(root.path())), ["gpu"]);
    }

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
        let system = home.path().join("system");
        fs::create_dir_all(system.join("conf.d")).unwrap();
        fs::write(
            system.join("ssh_config"),
            "Host desk shared\nInclude conf.d/*",
        )
        .unwrap();
        fs::write(
            system.join("conf.d/lab"),
            "Include ssh_config\nHost system-gpu",
        )
        .unwrap();
        assert_eq!(
            aliases(Some(home.path()), Some(&system)),
            ["train", "eval", "desk", "shared", "system-gpu"]
        );
    }
}
