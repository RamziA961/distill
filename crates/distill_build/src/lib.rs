//! Code that distill's crates run while they are being built.
//!
//! Before Cargo compiles a crate, it runs the crate's build script, `build.rs`. What more than one
//! of these scripts needs is here, so that it is only written once. None of it ends up in the app.
//!
//! To use it, a crate lists `distill_build` under `[build-dependencies]` in its `Cargo.toml`.
//!
//! - [`shader_pages`] gives each shader a page in the Rust docs.

pub mod shader_pages;
