//! The constants `src/version.rs` reads. The original takes them from git, which here would be this
//! repository's, and would build everything on top of this crate again after every commit.

use std::collections::hash_map::RandomState;
use std::hash::BuildHasher as _;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rustc-env=VERGEN_GIT_SHA=c3bbdf7");
    println!("cargo:rustc-env=VERGEN_GIT_COMMIT_DATE=2026-11-15");
    println!("cargo:rustc-env=VERGEN_BUILD_DATE=2026-11-15");
    let id = RandomState::new().hash_one("build");
    println!("cargo:rustc-env=LIBRESPOT_BUILD_ID={:08x}", id as u32);
}
