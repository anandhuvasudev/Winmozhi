fn main() {
    windows_reactor_setup::as_self_contained();

    println!("cargo:rerun-if-changed=app-icon.rc");
    println!("cargo:rerun-if-changed=../../assets/WindowIcon.ico");

    embed_resource::compile("app-icon.rc", embed_resource::NONE)
        .manifest_required()
        .expect("Failed to embed WinMozhi application icon");
}