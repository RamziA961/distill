//! What the app and its clients share because they run on the same computer: the folders that
//! distill uses, the user's settings, and the connection to the app's windows. What they say to
//! each other is in `distill_protocol`, which does not depend on where they run.
//!
//! Everything that differs between Linux, macOS and Windows belongs here if both sides need it.
//! A browser has none of this, so the website does not use this crate.

pub mod connection;
pub mod folders;
pub mod server;
pub mod settings;
