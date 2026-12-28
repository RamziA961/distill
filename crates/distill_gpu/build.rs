//! Makes a page of the Rust docs from each shader.

fn main() {
    distill_build::shader_pages::write("src/shaders");
}
