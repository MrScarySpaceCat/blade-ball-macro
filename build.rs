fn main() {
    // Embed Windows PE version info so the exe carries proper metadata
    // instead of looking like a bare, metadata-less binary.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=assets/version.rc");
        embed_resource::compile("assets/version.rc", embed_resource::NONE);
    }
}