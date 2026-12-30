pub fn check_version() {
    println!("cargo:rerun-if-changed=../VERSION");
    println!("cargo:rerun-if-changed=Cargo.toml");
    assert_eq!(
        env!("CARGO_PKG_VERSION"),
        include_str!("../VERSION").trim(),
        "Version mismatch. Run python tools/sync_version.py from the project root."
    );
}
