fn main() {
    // The interface is built by `npm run build` in ui/. Without it (a plain
    // `cargo build` of the workspace) a stand-in page keeps the build going.
    let dist = std::path::Path::new("ui/dist");
    if !dist.join("index.html").exists() {
        std::fs::create_dir_all(dist).expect("ui/dist");
        std::fs::write(
            dist.join("index.html"),
            "<!doctype html><title>DiskSight</title><p style=\"font-family:sans-serif;padding:2em\">\
             The interface isn't built: run <code>npm install &amp;&amp; npm run build</code> in crates/app/ui, then build again.</p>",
        )
        .expect("ui/dist/index.html");
    }
    println!("cargo:rerun-if-changed=ui/dist");
    tauri_build::build();
}
