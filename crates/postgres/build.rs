//! The migrations are embedded, so a new one must rebuild this crate.

fn main() {
    println!("cargo:rerun-if-changed=../../db/migrations");
}
