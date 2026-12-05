//! Rebuilds the crate when a migration changes.
fn main() {
    println!("cargo::rerun-if-changed=database/migrations");
}
