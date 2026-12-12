fn main() {
    println!("cargo:rerun-if-changed=ui");
    #[cfg(feature = "original-ui")]
    {
        println!("cargo:rerun-if-changed=renderer/dist");
        println!("cargo:rerun-if-changed=renderer/tauri.conf.json");
    }
    #[cfg(feature = "desktop")]
    tauri_build::build()
}
