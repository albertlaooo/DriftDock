// Embeds assets/driftdock.ico as resource 1 in every program, so Explorer,
// the Start menu and the installer's uninstall entry show it.
fn main() {
    println!("cargo:rerun-if-changed=assets/driftdock.rc");
    println!("cargo:rerun-if-changed=assets/driftdock.ico");
    embed_resource::compile("assets/driftdock.rc", embed_resource::NONE)
        .manifest_optional()
        .unwrap();
}
