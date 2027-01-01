//! What only works on the agent's own computer: finding, choosing and opening the app's windows,
//! and calling them over their local sockets. The tools and pages only use [`App`] and
//! [`Session`] of this, and do not know how a window is reached.

mod client;
mod launch;
mod session;
mod unfinished;

pub use client::{App, CallError};
pub use session::{Session, TOOL, tool};
