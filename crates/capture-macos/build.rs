fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").unwrap() != "macos" {
        return;
    }
    let out = std::env::var("OUT_DIR").unwrap();
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap();
    let target = if arch == "aarch64" {
        "arm64-apple-macosx13.0"
    } else {
        "x86_64-apple-macosx13.0"
    };
    let compiler = std::process::Command::new("xcrun")
        .args(["--find", "swiftc"])
        .output()
        .unwrap();
    let path = String::from_utf8(compiler.stdout).unwrap();
    let root = std::path::Path::new(path.trim())
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let status = std::process::Command::new("xcrun")
        .args([
            "swiftc",
            "-swift-version",
            "5",
            "-Osize",
            "-parse-as-library",
            "-target",
            target,
            "-emit-library",
            "-static",
            "-module-name",
            "QuarkCapture",
            "Capture.swift",
            "-o",
            &format!("{out}/libQuarkCapture.a"),
        ])
        .status()
        .unwrap();
    assert!(status.success());
    println!("cargo:rerun-if-changed=Capture.swift");
    println!("cargo:rustc-link-search=native={out}");
    println!(
        "cargo:rustc-link-search=native={}/lib/swift/macosx",
        root.display()
    );
    println!("cargo:rustc-link-search=native=/usr/lib/swift");
    println!("cargo:rustc-link-lib=static=QuarkCapture");
    for name in [
        "Foundation",
        "AVFoundation",
        "ScreenCaptureKit",
        "CoreMedia",
        "VideoToolbox",
        "CoreGraphics",
        "CoreAudio",
        "CoreVideo",
        "AudioToolbox",
        "AppKit",
    ] {
        println!("cargo:rustc-link-lib=framework={name}");
    }
}
