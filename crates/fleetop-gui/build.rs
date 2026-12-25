fn main() {
    // Shared targets must rebuild Fleetop when the source checkout changes.
    println!("cargo::rerun-if-env-changed=FLEETOP_WORKTREE");
    println!("cargo::rerun-if-changed=assets/icon.ico");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        winresource::WindowsResource::new()
            .set_icon_with_id("assets/icon.ico", "1")
            .compile()
            .expect("embed Fleetop window icon");
    }
}
