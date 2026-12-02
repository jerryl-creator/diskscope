//! Embeds the icon and version info into the Windows .exe.
include!("../../packaging/windows-resource.rs");

fn main() {
    windows_resource("diskscope disk analyzer (terminal)");
}
