//! The compiler's version is part of every evidence record ("platform: ... / rust 1.90.0"). std
//! keeps no such constant, so the build asks the compiler and hands the answer on.

use std::process::Command;

fn main() {
    let compiler = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_string());
    // `rustc 1.90.0 (hash date)`: the version is the second word, as Python's `3.12.14` was.
    let version = Command::new(&compiler)
        .arg("--version")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .and_then(|text| text.split_whitespace().nth(1).map(str::to_string))
        .unwrap_or_else(|| "unknown".to_string());
    println!("cargo:rustc-env=RUSTC_VERSION={version}");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=RUSTC");
}
