//! How the preview is drawn. Each page is a shader, with a comment on how it works and its code.
//!
//! The preview has no mesh to draw. It follows a ray through the field for each pixel, until it
//! reaches the surface. [`raymarcher`] is where this starts. [`section_plane`] draws the plane that
//! cuts a model open.
//!
//! These are not Rust modules, and only exist in the docs. The shaders that turn a mesh into a
//! field and run scripts on it are in [`distill_gpu::shaders`].

/// Adds a page for each of these shaders. The build script makes the pages.
macro_rules! shader_pages {
    ($($name:ident)*) => {
        $(
            #[doc = include_str!(concat!(env!("OUT_DIR"), "/", stringify!($name), ".md"))]
            pub mod $name {}
        )*
    };
}

shader_pages! {
    raymarch_field raymarch_march raymarch_ray raymarch_section raymarch_views raymarcher
    section_plane sparse_field
}
