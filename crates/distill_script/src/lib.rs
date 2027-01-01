//! The language that users write steps in: compiling a script, finding its parameters, and changing
//! its text.
//!
//! Scripts are written in WESL, which is WGSL with imports. All of this runs on the CPU, so a script
//! can be checked with every edit and on a machine without a GPU. `distill_gpu` builds the compiled
//! script for the GPU and runs it.
//!
//! ```
//! use distill_script::{Modules, Script, set_value};
//!
//! const FLAT_BASE: &str = "
//!     import distill::sdf::{plane, op_difference};
//!
//!     override height: f32 = 0.0;
//!
//!     fn sdf(p: vec3<f32>, d: f32) -> f32 {
//!         return op_difference(d, plane(p, vec3<f32>(0.0, 1.0, 0.0), height));
//!     }
//! ";
//!
//! let script = Script::compile(FLAT_BASE)?;
//! assert_eq!(script.parameters()[0].name, "height");
//!
//! // The user changes a value, which is written into the text.
//! let text = set_value(FLAT_BASE, &Modules::default(), None, "height", 0.5)?;
//! assert!(text.contains("height: f32 = 0.5;"));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Words used here
//!
//! - **Script**: the text of a step. Its function `sdf` is given a point and the distance that the
//!   steps before left there, and returns the new distance.
//! - **Parameter**: an `override` declaration in a script, whose number the user can change.
//! - **Module**: a named text of parameters and functions that the steps of an object share.
//! - **Library**: the shaders that are built into this crate and that a script can import, such as
//!   `distill::sdf`.
//!
//! # Where to find things
//!
//! - **Compiling**: [`Script`] and [`Modules`]. [`ScriptError`] says what is wrong, and where.
//! - **Parameters**: [`Parameter`] describes one, and [`ScriptValues`] are the numbers to run with.
//! - **Changing a text**: [`set_value`], [`set_unit`] and [`with_module_renamed`]. They leave the
//!   rest of it as it is. [`read_parameters`] also works while a text does not compile.
//! - **The library**: [`shaders`] compiles it, describes it to people who write scripts, and has a
//!   page on each shader.

mod attributes;
mod modules;
mod parameters;
mod script;
pub mod shaders;
mod value_unit;
mod written;

pub use attributes::{Places, start_at};
pub use modules::{Modules, check_module_name, with_module_renamed};
pub use parameters::{Limits, Parameter, ParameterType, ScriptValues};
pub use script::{ENTRY_FUNCTION, Script, ScriptError};
pub use value_unit::ValueUnit;
pub use written::{
    SetValueError, changed_values, read_parameters, replace_value, set_unit, set_value,
};
