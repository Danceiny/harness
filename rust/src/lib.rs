//! harness: the engineer kernel behind the `harness` command and its hooks.

#[cfg(test)]
mod testutil;

pub mod asks;
pub mod auth;
pub mod bootstrap;
pub mod brief;
pub mod claims;
pub mod cli;
pub mod clock;
pub mod commands;
pub mod config;
pub mod contract;
pub mod data;
pub mod doctor;
pub mod economics;
pub mod evolve;
pub mod evidence;
pub mod handoff;
pub mod hooks;
pub mod inbox;
pub mod integrations;
pub mod journal;
pub mod leases;
pub mod lineage;
pub mod loopx;
pub mod machine;
pub mod memory;
pub mod notify;
pub mod openviking;
pub mod paths;
pub mod report;
pub mod retro;
pub mod route;
pub mod rsi;
pub mod rules;
pub mod shell;
pub mod task_recall;
pub mod tasks;
pub mod toml_edit;
pub mod toolgen;
pub mod tools;
pub mod tripwires;
pub mod util;
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
