use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rustc-link-arg-bins=-Tdefmt.x");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("memory.x"), include_bytes!("memory.x")).unwrap();
    println!("cargo:rustc-link-search={}", out.display());
    println!("cargo:rerun-if-changed=memory.x");
}
