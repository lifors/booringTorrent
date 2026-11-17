fn main() {
    println!("cargo:rerun-if-changed=assets/windows.rc");
    println!("cargo:rerun-if-changed=assets/branding/boringTorrent.ico");
    println!("cargo:rerun-if-changed=assets/branding/torrent-document.ico");
    println!("cargo:rerun-if-changed=assets/branding/boringTorrent.res");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let resource = if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
            "assets/branding/boringTorrent.res"
        } else {
            "assets/windows.rc"
        };
        embed_resource::compile(resource, embed_resource::NONE)
            .manifest_required()
            .expect("failed to embed the boringTorrent application icon");
    }
}
