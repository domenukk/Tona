fn main() {
    #[cfg(feature = "cxx")]
    {
        let target_arch =
            std::env::var("CARGO_CFG_TARGET_ARCH").expect("CARGO_CFG_TARGET_ARCH set by Cargo");
        let target_os =
            std::env::var("CARGO_CFG_TARGET_OS").expect("CARGO_CFG_TARGET_OS set by Cargo");
        let has_all_modules = std::env::var_os("CARGO_FEATURE_ALL_MODULES").is_some();
        if target_arch != "wasm32" && target_os != "none" && has_all_modules {
            cxx_build::bridge("src/modules/ara.rs")
                .file("src/modules/ara_ffi.cc")
                .include("include")
                .flag_if_supported("-std=c++14")
                .compile("ara_host");

            println!("cargo:rerun-if-changed=src/modules/ara.rs");
            println!("cargo:rerun-if-changed=src/modules/ara_ffi.cc");
            println!("cargo:rerun-if-changed=include/ara/AraInterface.h");
        }
    }

    println!("cargo:rerun-if-changed=src/c_api.rs");
}
