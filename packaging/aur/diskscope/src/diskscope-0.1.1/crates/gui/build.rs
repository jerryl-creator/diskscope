//! Windows gives the main thread a 1 MB stack, which GPU shader setup can
//! overflow (a hard crash with no message). Reserve 8 MB instead.
include!("../../packaging/windows-resource.rs");

fn main() {
    windows_resource("diskscope disk analyzer");
    let target = std::env::var("TARGET").unwrap_or_default();
    if target.contains("windows") {
        if target.contains("msvc") {
            println!("cargo:rustc-link-arg-bins=/STACK:8388608");
        } else {
            println!("cargo:rustc-link-arg-bins=-Wl,--stack,8388608");
        }
    }
}
