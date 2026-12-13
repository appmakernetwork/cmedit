use std::{env, path::PathBuf, process::Command};

fn main() {
    for key in ["CC", "AR"] {
        println!("cargo:rerun-if-env-changed={key}");
    }
    if env::var_os("CARGO_CFG_UNIX").is_none() {
        return;
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let cc = env::var_os("CC").unwrap_or_else(|| "cc".into());
    let ar = env::var_os("AR").unwrap_or_else(|| "ar".into());
    let mut archive = Command::new(ar);
    archive.arg("rcs").arg(out.join("libterm.a"));
    let mut sources = vec!["posix"];
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        sources.push("gui");
    }
    for name in sources {
        let source = format!("src/platform/{name}.c");
        println!("cargo:rerun-if-changed={source}");
        let obj = out.join(format!("{name}.o"));
        assert!(
            Command::new(&cc)
                .args([
                    "-std=c11", "-Wall", "-Wextra", "-O2", "-fPIC", "-c", &source, "-o"
                ])
                .arg(&obj)
                .status()
                .unwrap()
                .success()
        );
        archive.arg(obj);
    }
    assert!(archive.status().unwrap().success());
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=term");
}
