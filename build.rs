//! On systems without the ALSA development package there is no unversioned
//! `libasound.so` to link against. Provide one (a symlink to the runtime
//! `libasound.so.2`) in OUT_DIR so cpal links everywhere.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("linux") {
        return;
    }
    let dirs = ["/usr/lib64", "/usr/lib", "/usr/lib/x86_64-linux-gnu", "/usr/lib/aarch64-linux-gnu", "/lib64", "/lib", "/lib/x86_64-linux-gnu"];
    if dirs.iter().any(|d| std::path::Path::new(d).join("libasound.so").exists()) {
        return; // dev package installed
    }
    let Some(runtime) = dirs.iter().map(|d| std::path::Path::new(d).join("libasound.so.2")).find(|p| p.exists()) else {
        return;
    };
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let link = out.join("libasound.so");
    let _ = std::fs::remove_file(&link);
    #[cfg(unix)]
    if std::os::unix::fs::symlink(&runtime, &link).is_ok() {
        println!("cargo:rustc-link-search=native={}", out.display());
    }
}
