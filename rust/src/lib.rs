//! harness: the engineer kernel behind the `harness` command and its hooks.
pub mod asks;
pub mod auth;
pub mod claims;
pub mod clock;
pub mod config;
pub mod contract;
pub mod data;
pub mod evidence;
pub mod handoff;
pub mod inbox;
pub mod journal;
pub mod leases;
pub mod lineage;
pub mod machine;
pub mod memory;
pub mod notify;
pub mod paths;
pub mod report;
pub mod retro;
pub mod rules;
pub mod shell;
pub mod tasks;
pub mod tools;
pub mod tripwires;
pub mod util;

#[cfg(test)]
mod testutil;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
