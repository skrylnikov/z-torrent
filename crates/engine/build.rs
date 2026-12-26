#[cfg(not(feature = "webrtc"))]
fn main() {}

#[cfg(feature = "webrtc")]
fn main() {
    use std::{env, path::PathBuf};
    println!("cargo:rerun-if-changed=io.cpp");
    println!("cargo:rerun-if-env-changed=RTC_PREFIX");
    let mut build = cc::Build::new();
    if let Some(prefix) = env::var_os("RTC_PREFIX").map(PathBuf::from) {
        build.include(prefix.join("include"));
        println!(
            "cargo:rustc-link-search=native={}",
            prefix.join("lib").display()
        );
    }
    build
        .cpp(true)
        .std("c++17")
        .define("RTC_ENABLE_MEDIA", "0")
        .flag_if_supported("-fvisibility=hidden")
        .file("io.cpp")
        .compile("ztio");
    println!("cargo:rustc-link-lib=datachannel");
    let origin = match env::var("CARGO_CFG_TARGET_OS").unwrap().as_str() {
        "macos" => "@loader_path",
        "linux" => "$ORIGIN",
        _ => panic!("unsupported platform"),
    };
    println!("cargo:rustc-cdylib-link-arg=-Wl,-rpath,{origin}");
}
