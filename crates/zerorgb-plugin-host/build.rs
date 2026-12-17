//! Rebuild when a bundled effect changes (they are embedded with `include_dir`).
fn main() {
    println!("cargo:rerun-if-changed=../../plugins/effects");
}
