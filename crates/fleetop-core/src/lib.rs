// The packaged updater and CLI suites share one interrupt-safe fixture owner.
#[cfg(test)]
#[allow(
    dead_code,
    reason = "Updater tests use only part of the shared CLI fixture"
)]
mod support {
    use crate::daemon::Client;
    include!("../tests/support/mod.rs");
}

pub mod daemon;
pub mod filter;
pub mod inventory;
pub mod model;
pub mod monitor;
#[cfg(windows)]
pub mod process;
pub mod settings;
pub mod sounds;
pub mod stats;
pub mod summary;
mod transport;
pub mod users;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const ICON_72_PNG: &[u8] = include_bytes!("../assets/icon-72.png");
