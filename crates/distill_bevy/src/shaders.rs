//! How the preview is drawn. Each page is a shader, with a comment on how it works and its code.
//!
//! The preview has no mesh to draw. It follows a ray through the field for each pixel, until it
//! reaches the surface. [`raymarcher`] is where this starts. [`section_plane`] draws the plane that
//! cuts a model open.
//!
//! These are not Rust modules, and only exist in the docs. The shaders that turn a mesh into a
//! field and run scripts on it are in [`distill_gpu::shaders`], and the library that all of them use
//! is in [`distill_script::shaders`].

// A page for each shader, which the build script makes.
include!(concat!(env!("OUT_DIR"), "/shader_pages.rs"));
