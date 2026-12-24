mod config;
pub mod terminal;

pub fn discover() -> Vec<String> {
    if let Some(root) = crate::UI_SMOKE.get() {
        return config::aliases(Some(root), None);
    }
    #[cfg(windows)]
    let system =
        std::env::var_os("ProgramData").map(|dir| std::path::PathBuf::from(dir).join("ssh"));
    #[cfg(not(windows))]
    let system = Some(std::path::PathBuf::from("/etc/ssh"));
    config::aliases(std::env::home_dir().as_deref(), system.as_deref())
}
