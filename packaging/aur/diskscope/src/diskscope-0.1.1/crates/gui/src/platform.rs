//! "Show in Explorer / file manager". Commands are started directly (no
//! shell), so file names cannot be misread as commands.

use std::path::Path;
use std::process::Command;

pub fn file_manager_name() -> &'static str {
    if cfg!(windows) { "Explorer" } else { "file manager" }
}

/// Opens the file manager with `path` selected (or its folder opened).
pub fn reveal(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // explorer parses its own command line: /select,"C:\path"
        Command::new("explorer")
            .raw_arg(format!("/select,\"{}\"", path.display()))
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("could not start Explorer: {e}"))
    }
    #[cfg(not(windows))]
    {
        // FileManager1.ShowItems selects the item (Dolphin, Nautilus,
        // Nemo…). Fall back to opening the containing folder.
        let uri = file_uri(path);
        let shown = Command::new("dbus-send")
            .args([
                "--session",
                "--print-reply",
                "--dest=org.freedesktop.FileManager1",
                "--type=method_call",
                "/org/freedesktop/FileManager1",
                "org.freedesktop.FileManager1.ShowItems",
            ])
            .arg(format!("array:string:{uri}"))
            .arg("string:")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if shown {
            return Ok(());
        }
        let dir = if path.is_dir() { path } else { path.parent().unwrap_or(path) };
        Command::new("xdg-open")
            .arg(dir)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("could not open the file manager: {e}"))
    }
}

/// `file://` URI with percent-encoding (RFC 3986 unreserved kept).
#[cfg_attr(windows, allow(dead_code))]
pub fn file_uri(path: &Path) -> String {
    let mut out = String::from("file://");
    for b in path.to_string_lossy().bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn uri_encoding() {
        assert_eq!(
            super::file_uri(std::path::Path::new("/home/j/My Files/naïve,1.txt")),
            "file:///home/j/My%20Files/na%C3%AFve%2C1.txt"
        );
    }
}
