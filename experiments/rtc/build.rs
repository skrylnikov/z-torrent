fn main() {
    println!("cargo:rerun-if-env-changed=RTC_PREFIX");
    println!("cargo:rerun-if-changed=../../crates/engine/io.cpp");
    let prefix = std::env::var_os("RTC_PREFIX").unwrap_or_else(|| "../../native/.deps".into());
    let prefix =
        std::fs::canonicalize(prefix).expect("set RTC_PREFIX to a libdatachannel installation");
    cc::Build::new()
        .cpp(true)
        .std("c++17")
        .define("RTC_ENABLE_MEDIA", "0")
        .include(prefix.join("include"))
        .file("../../crates/engine/io.cpp")
        .compile("ztio");
    let lib = prefix.join("lib");
    println!("cargo:rustc-link-search=native={}", lib.display());
    println!("cargo:rustc-link-lib=datachannel");
    println!("cargo:rustc-link-arg=-Wl,-rpath,{}", lib.display());
}
