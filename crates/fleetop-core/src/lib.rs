pub mod model;
pub mod monitor;
#[cfg(windows)]
pub mod process;
mod transport;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
