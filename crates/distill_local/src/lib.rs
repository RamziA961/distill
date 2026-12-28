//! What programs need to find and talk to distill on the same computer: its folders, the user's
//! settings, and the connection to its windows.
//!
//! The app uses this, and so do its clients: the MCP server, and `distill call` on the command
//! line. Both sides have to agree on where things are, so this is the only place that says so. If
//! Linux, macOS and Windows differ in something that both sides need, that is dealt with here too.
//!
//! This asks an open window for its status:
//!
//! ```no_run
//! use std::time::Duration;
//!
//! use distill_local::connection::Windows;
//! use distill_protocol::{Request, method};
//!
//! # fn main() -> std::io::Result<()> {
//! let windows = Windows::users().expect("this computer has a folder for them");
//! let window = windows.open()?[0];
//! let request = Request {
//!     method: method::STATUS.into(),
//!     params: None,
//!     folder: None,
//! };
//! let answer = windows.connect(window)?.call(request, Duration::from_secs(5))?;
//! # Ok(())
//! # }
//! ```
//!
//! What can be asked, and the answers, are in `distill_protocol`. That does not depend on where the
//! two sides run. A browser has no such folders or connections, so the website does not use this
//! crate.

pub mod connection;
pub mod folders;
pub mod server;
pub mod settings;
