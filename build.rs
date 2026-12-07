// Embeds the icon (assets/driftdock.ico, as resource 1) and the version
// details in both programs. Explorer, Task Manager and Windows' own prompts
// show these: the name, the version and who made it.

use std::path::PathBuf;
use std::{env, fs};

const COMPANY: &str = "Albert Lao";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/driftdock.ico");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    // Next to the .rc files, so they can name it without a path.
    fs::copy("assets/driftdock.ico", out.join("driftdock.ico")).unwrap();
    for (bin, description) in [("driftdock", "DriftDock"), ("driftdock-settings", "DriftDock Settings")] {
        // Not named after the program: the linker writes its own files there.
        let rc = out.join(format!("{bin}-resources.rc"));
        fs::write(&rc, resources(bin, description)).unwrap();
        embed_resource::compile_for(&rc, [bin], embed_resource::NONE)
            .manifest_optional()
            .unwrap();
    }
}

fn resources(bin: &str, description: &str) -> String {
    let version = env::var("CARGO_PKG_VERSION").unwrap();
    let part = |name: &str| env::var(format!("CARGO_PKG_VERSION_{name}")).unwrap();
    // Windows wants four numbers; a "-alpha" suffix only fits in the text.
    let numbers = format!("{},{},{},0", part("MAJOR"), part("MINOR"), part("PATCH"));
    format!(
        r#"1 ICON "driftdock.ico"

1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
FILEOS 0x40004L
FILETYPE 0x1L
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "{COMPANY}"
      VALUE "FileDescription", "{description}"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "{bin}"
      VALUE "LegalCopyright", "Copyright (c) 2026 {COMPANY}"
      VALUE "OriginalFilename", "{bin}.exe"
      VALUE "ProductName", "DriftDock"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    )
}
