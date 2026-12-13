use std::{env, path::PathBuf, process::Command};
fn main() {
    if env::var("CARGO_CFG_TARGET_OS").unwrap() != "windows" {
        return;
    }
    println!("cargo:rerun-if-changed=../../packaging/quarkrec.ico");
    println!("cargo:rerun-if-changed=../../packaging/app.rc");
    let mut rc = PathBuf::from(env::var_os("ProgramFiles(x86)").unwrap())
        .join("Windows Kits/10/bin")
        .read_dir()
        .unwrap()
        .flatten()
        .map(|e| e.path().join("x64/rc.exe"))
        .filter(|p| p.exists())
        .collect::<Vec<_>>();
    rc.sort();
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("app.res");
    let status = Command::new(rc.last().expect("Windows 10 SDK required"))
        .current_dir("../../packaging")
        .args(["/nologo", "/fo"])
        .arg(&output)
        .arg("app.rc")
        .status()
        .unwrap();
    assert!(status.success());
    println!("cargo:rustc-link-arg={}", output.display());
}
