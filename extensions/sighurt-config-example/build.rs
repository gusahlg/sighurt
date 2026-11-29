//! Points the crate at the experience `SIGHURT_EXPERIENCE` names, if it names one
//! (docs/rewrite/customization-2026-11-29.md, B): writes `#[path = "<the file>"] mod
//! experience;` into `OUT_DIR` and sets the cfg `sighurt_experience`, which `lib.rs` includes
//! in place of its own `src/experience.rs`. Unset or empty, it does nothing. A path that is not
//! absolute, or names no file, stops the build. rustc's dependency information covers the file,
//! so changing it rebuilds this crate and what depends on it, nothing else.

use std::path::Path;

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-env-changed=SIGHURT_EXPERIENCE");
    println!("cargo::rustc-check-cfg=cfg(sighurt_experience)");
    let Some(file) = std::env::var_os("SIGHURT_EXPERIENCE").filter(|file| !file.is_empty()) else {
        return;
    };
    let path = Path::new(&file);
    let fail = |why: &str| -> ! {
        panic!("SIGHURT_EXPERIENCE={}: {why}", path.display());
    };
    if !path.is_absolute() {
        fail("the experience is named by an absolute path");
    }
    if !path.is_file() {
        fail("there is no such file");
    }
    let Some(text) = path.to_str() else {
        fail("the path is not UTF-8");
    };
    // Again when the file comes or goes, so a missing one is this message, not rustc's.
    println!("cargo::rerun-if-changed={text}");
    println!("cargo::rustc-cfg=sighurt_experience");
    let out = std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR");
    // `{:?}` writes the path as a Rust string literal, escapes and all.
    let stub = format!("#[path = {text:?}]\nmod experience;\n");
    if let Err(error) = std::fs::write(Path::new(&out).join("experience.rs"), stub) {
        panic!("cannot write the experience's stub: {error}");
    }
}
