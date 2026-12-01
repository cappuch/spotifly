fn main() {
    println!("cargo:rerun-if-changed=packaging");
    // The .exe icon. GPUI uses resource 1 for the window too.
    #[cfg(windows)]
    embed_resource::compile("packaging/spotifly.rc", embed_resource::NONE).manifest_optional().unwrap();
}
