//! harness: the engineer kernel behind the `harness` command and its hooks.
pub mod config;
pub mod contract;
pub mod data;
pub mod paths;
pub mod rules;
pub mod util;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
