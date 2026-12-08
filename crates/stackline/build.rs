// The UI is embedded from ui/dist. Create a placeholder when it has not been
// built yet, so `cargo build` and `cargo test` work on a fresh checkout.
fn main() {
    let dist = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ui/dist");
    if !dist.join("index.html").exists() {
        std::fs::create_dir_all(&dist).unwrap();
        std::fs::write(
            dist.join("index.html"),
            "<!doctype html><title>Stackline</title><p>The UI has not been built. Run <code>npm run build</code> in <code>ui/</code>.</p>",
        )
        .unwrap();
    }
    println!("cargo:rerun-if-changed=../../ui/dist/index.html");
    // Self-update downloads the release binary built for the same target.
    println!("cargo:rustc-env=STACKLINE_TARGET={}", std::env::var("TARGET").unwrap());
    println!("cargo:rerun-if-changed=updater.pub");
    // Updates signed before this build are downgrades. Release builds start
    // fresh, so this is when they were built; a reused local build script
    // reports an earlier time, which only lets more through.
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    println!("cargo:rustc-env=STACKLINE_BUILT_AT={now}");
}
