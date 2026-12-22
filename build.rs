fn main() {
    println!("cargo:rerun-if-changed=manifest/trun.manifest");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
        && std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
    {
        let file = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap())
            .join("manifest/trun.manifest");
        println!("cargo:rustc-link-arg-bin=trun=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bin=trun=/MANIFESTINPUT:{}",
            file.display()
        );
    }
}
