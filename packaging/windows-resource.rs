// Shared by crates/gui/build.rs and crates/tui/build.rs via include!().
// Embeds the app icon and version information into Windows executables.
fn windows_resource(description: &str) {
    let target = std::env::var("TARGET").unwrap_or_default();
    if !target.contains("windows") {
        return;
    }
    let dir = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let icon = dir.join("../../packaging/diskscope.ico").canonicalize().expect("packaging/diskscope.ico");
    println!("cargo:rerun-if-changed={}", icon.display());
    let ver = std::env::var("CARGO_PKG_VERSION").unwrap();
    let mut nums: Vec<u32> = ver.split('.').map(|p| p.parse().unwrap_or(0)).collect();
    nums.resize(4, 0);
    let commas = nums.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
    let rc = format!(
        r#"1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {commas}
PRODUCTVERSION {commas}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "diskscope"
      VALUE "FileDescription", "{description}"
      VALUE "FileVersion", "{ver}"
      VALUE "ProductName", "diskscope"
      VALUE "ProductVersion", "{ver}"
      VALUE "LegalCopyright", "MIT OR Apache-2.0"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#,
        // Native Windows canonicalize() gives a \\?\ path, which rc.exe rejects.
        icon = icon.display().to_string().trim_start_matches(r"\\?\").replace('\\', "/"),
    );
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("diskscope.rc");
    std::fs::write(&out, rc).unwrap();
    embed_resource::compile(&out, embed_resource::NONE)
        .manifest_required()
        .expect("embedding the Windows icon and version info failed");
}
