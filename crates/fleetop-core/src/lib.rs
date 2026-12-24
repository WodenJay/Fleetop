pub mod daemon;
pub mod filter;
pub mod inventory;
pub mod model;
pub mod monitor;
#[cfg(windows)]
pub mod process;
pub mod settings;
pub mod sounds;
pub mod summary;
mod transport;
pub mod users;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
