//! The operation of a built-in step. This converts between the names that clients use and those
//! that the pipeline uses, and has the editor's descriptions.

use distill_core::object::{BuiltIn, Operation, Setting};
use distill_protocol::Operation as Named;
use distill_script::{Limits, Parameter, ParameterType};

/// The operation that a client calls `operation`.
pub fn from_client(operation: Named) -> Operation {
    match operation {
        Named::TrueDistances => Operation::TrueDistances,
        Named::RemoveCrumbs => Operation::RemoveCrumbs,
    }
}

/// What clients call `operation`.
#[cfg(not(target_family = "wasm"))]
pub fn for_client(operation: Operation) -> Named {
    match operation {
        Operation::TrueDistances => Named::TrueDistances,
        Operation::RemoveCrumbs => Named::RemoveCrumbs,
    }
}

/// The values of `built_in`, described in the same way as the parameters of a script.
pub fn parameters(built_in: &BuiltIn) -> Vec<Parameter> {
    let parameter = |(setting, value): (&Setting, f64)| Parameter {
        name: setting.name.to_string(),
        ty: ParameterType::F32,
        default: Some(value),
        formula: None,
        required: false,
        choices: Vec::new(),
        unit: None,
        limits: Limits {
            min: Some(setting.min),
            max: Some(setting.max),
            nudge: None,
        },
        about: Some(setting.about.to_string()),
    };
    built_in.values().map(parameter).collect()
}

/// What the editor says about an operation.
pub struct About {
    /// The name shown in menus.
    pub title: &'static str,
    /// What the operation does, in one line.
    pub does: &'static str,
    /// When to use the operation, and what to know about it.
    pub when: &'static str,
    /// A picture of what the operation does to a model, as a PNG.
    pub picture: &'static [u8],
}

/// What the editor says about `operation`.
pub fn about(operation: Operation) -> About {
    match operation {
        Operation::TrueDistances => About {
            title: "True distances",
            does: "Measures the distances around the model again from its surface, which stays \
                   where it is.",
            when: "Add it before a hollow or an offset, after a step that distorts the model: a \
                   twist, a bend, ripples or a smooth join. Without it the wall comes out \
                   uneven. It takes longer than most scripts and softens sharp edges a little.",
            picture: include_bytes!("../../assets/steps/true_distances.png"),
        },
        Operation::RemoveCrumbs => About {
            title: "Remove crumbs",
            does: "Removes small loose pieces, which touch nothing else, and leaves the rest as it is.",
            when: "Add it after a web, a lattice or a cut that leaves crumbs, or first on a mesh \
                   with stray parts. Pieces go if they are small next to the largest: under a \
                   hundredth of its volume, unless you set another percentage.",
            picture: include_bytes!("../../assets/steps/remove_crumbs.png"),
        },
    }
}
