use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=src/platform/posix.c");
    println!("cargo:rerun-if-env-changed=CC");
    println!("cargo:rerun-if-env-changed=AR");
    if env::var_os("CARGO_CFG_UNIX").is_none() {
        return;
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let obj = out.join("term.o");
    let lib = out.join("libterm.a");
    let cc = env::var_os("CC").unwrap_or_else(|| "cc".into());
    let ar = env::var_os("AR").unwrap_or_else(|| "ar".into());
    assert!(
        Command::new(cc)
            .args([
                "-std=c11",
                "-Wall",
                "-Wextra",
                "-O2",
                "-fPIC",
                "-c",
                "src/platform/posix.c",
                "-o"
            ])
            .arg(&obj)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new(ar)
            .arg("rcs")
            .arg(lib)
            .arg(obj)
            .status()
            .unwrap()
            .success()
    );
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=term");
}
