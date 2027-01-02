fn main() {
    #[cfg(target_os = "macos")]
    {
        println!("cargo:rerun-if-changed=src/startup.m");
        cc::Build::new()
            .file("src/startup.m")
            .flag("-fobjc-arc")
            .compile("startup");
    }
    tauri_build::build()
}
