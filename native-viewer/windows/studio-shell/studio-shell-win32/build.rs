use std::env;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-env-changed=TRV_LIB_DIR");
    println!("cargo:rerun-if-changed=build.rs");

    if let Ok(lib_dir) = env::var("TRV_LIB_DIR") {
        let p = PathBuf::from(&lib_dir);
        println!("cargo:rustc-link-search=native={}", p.display());
    } else {
        println!("cargo:rustc-link-search=native=.");
    }

    println!("cargo:rustc-link-lib=dylib=tailremote_native_viewer");
    println!("cargo:rustc-link-lib=dylib=user32");
    println!("cargo:rustc-link-lib=dylib=gdi32");
    println!("cargo:rustc-link-lib=dylib=kernel32");
}
