fn main() {
    // toolchain versions for Settings -> About -> Credits (captured at build time, not guessed)
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into());
    let rv = std::process::Command::new(rustc)
        .arg("--version")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.split_whitespace().nth(1).unwrap_or("").to_string())
        .unwrap_or_default();
    println!("cargo:rustc-env=BUILD_RUSTC_VERSION={rv}");
    let msvc = std::env::var("VCToolsVersion").unwrap_or_default();
    let sdk = std::env::var("WindowsSDKVersion").unwrap_or_default().trim_end_matches(['\\', '/']).to_string();
    println!("cargo:rustc-env=BUILD_MSVC_VERSION={msvc}");
    println!("cargo:rustc-env=BUILD_WINSDK_VERSION={sdk}");
    println!("cargo:rerun-if-env-changed=VCToolsVersion");
    println!("cargo:rerun-if-env-changed=WindowsSDKVersion");
    tauri_build::build()
}
