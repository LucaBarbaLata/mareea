//! Tells the program what it was built from, for the app's About page: the commit and its date, and
//! which Sonora the repository is.

use std::process::Command;

fn main() {
    // written at every commit and checkout
    println!("cargo:rerun-if-changed=../../.git/logs/HEAD");
    println!("cargo:rerun-if-changed=../../Cargo.toml");
    println!("cargo:rerun-if-changed=build.rs");
    let commit = git(&["log", "-1", "--format=%h"]);
    let date = git(&["log", "-1", "--format=%cs"]);
    println!("cargo:rustc-env=SONORAD_COMMIT={commit}");
    println!("cargo:rustc-env=SONORAD_DATE={date}");
    println!("cargo:rustc-env=SONORAD_SONORA={}", sonora());
}

/// What git prints, or nothing outside a repository.
fn git(args: &[&str]) -> String {
    Command::new("git")
        .args(args)
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned())
        .unwrap_or_default()
}

/// The workspace's version, which is Sonora's; sonorad has one of its own.
fn sonora() -> String {
    let workspace = std::fs::read_to_string("../../Cargo.toml").unwrap_or_default();
    workspace
        .split("[workspace.package]")
        .nth(1)
        .and_then(|package| package.lines().find_map(|l| l.strip_prefix("version = ")))
        .map(|version| version.trim_matches('"').to_owned())
        .unwrap_or_default()
}
