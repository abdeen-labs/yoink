// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Gives `yoinkd.exe` a version resource and the app icon (architecture 16, D-46), so Task
//! Manager, Explorer and the installer's "close this program" prompts name it "Yoink recorder".
//! The resource section is data only: nothing of it is loaded or run while the recorder works.

fn main() {
    let icon = "../../apps/ui/src-tauri/icons/icon.ico";
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={icon}");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = tauri_winres::WindowsResource::new();
    // FileVersion, ProductVersion and the numeric versions come from the crate's version.
    res.set_language(0x0409) // English (United States)
        .set("FileDescription", "Yoink recorder")
        .set("ProductName", "Yoink")
        .set("CompanyName", "Abdeen Industries")
        .set("LegalCopyright", "Copyright 2026 Abdeen Industries")
        .set("OriginalFilename", "yoinkd.exe")
        .set("InternalName", "yoinkd")
        .set_icon(icon);
    if let Err(e) = res.compile() {
        panic!("cannot compile the version resource of yoinkd.exe: {e}");
    }
}
