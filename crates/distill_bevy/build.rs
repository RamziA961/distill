//! Makes a page of the Rust docs from each shader.

#[path = "../../scripts/shader_pages.rs"]
mod shader_pages;

fn main() {
    shader_pages::write("src/shaders");
}
