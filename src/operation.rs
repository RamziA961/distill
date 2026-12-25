//! A built-in step's operation as clients name it, and as the pipeline does.

use distill_bevy::Operation;
use distill_protocol::Operation as Named;

/// The operation a client names as `operation`.
pub fn from_client(operation: Named) -> Operation {
    match operation {
        Named::TrueDistances => Operation::TrueDistances,
    }
}

/// What clients name `operation` as.
#[cfg(feature = "remote")]
pub fn for_client(operation: Operation) -> Named {
    match operation {
        Operation::TrueDistances => Named::TrueDistances,
    }
}
