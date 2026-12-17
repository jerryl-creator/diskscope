//! File-type categories, decided by extension.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Category {
    Video,
    Images,
    Audio,
    Documents,
    Archives,
    Apps,
    Code,
    Other,
}

impl Category {
    pub const COUNT: usize = 8;
    pub const ALL: [Category; Self::COUNT] = [
        Category::Video,
        Category::Images,
        Category::Audio,
        Category::Documents,
        Category::Archives,
        Category::Apps,
        Category::Code,
        Category::Other,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Category::Video => crate::t!("Video"),
            Category::Images => crate::t!("Images"),
            Category::Audio => crate::t!("Audio"),
            Category::Documents => crate::t!("Documents"),
            Category::Archives => crate::t!("Archives & disk images"),
            Category::Apps => crate::t!("Apps & games"),
            Category::Code => crate::t!("Code & dev"),
            Category::Other => crate::t!("Other"),
        }
    }

    pub fn index(self) -> usize {
        self as usize
    }

    /// Category of a file name, by its extension.
    pub fn of(name: &str) -> Category {
        let Some((_, ext)) = name.rsplit_once('.') else {
            return Category::Other;
        };
        // Lower-cased on the stack: this runs for every file of a scan.
        let mut buf = [0u8; 8];
        if ext.len() > buf.len() {
            return Category::Other; // longer than any extension below
        }
        let buf = &mut buf[..ext.len()];
        for (b, c) in buf.iter_mut().zip(ext.bytes()) {
            *b = c.to_ascii_lowercase();
        }
        match std::str::from_utf8(buf).unwrap_or("") {
            "mp4" | "mkv" | "mov" | "avi" | "wmv" | "webm" | "m4v" | "flv" | "mpg" | "mpeg" | "ts" | "m2ts"
            | "3gp" | "vob" | "bik" | "bk2" | "usm" => Category::Video,
            "jpg" | "jpeg" | "png" | "gif" | "bmp" | "webp" | "tif" | "tiff" | "heic" | "heif" | "raw" | "cr2"
            | "cr3" | "nef" | "nrw" | "arw" | "srf" | "sr2" | "dng" | "pef" | "srw" | "dcr" | "orf" | "rw2" | "raf" | "psd" | "svg" | "ico" | "avif" | "xcf" => Category::Images,
            "mp3" | "flac" | "wav" | "aac" | "ogg" | "opus" | "m4a" | "wma" | "aiff" | "alac" | "mid" => {
                Category::Audio
            }
            "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "odt" | "ods" | "odp" | "txt" | "md"
            | "rtf" | "epub" | "csv" | "pages" | "key" | "numbers" | "ttf" | "otf" | "ttc" | "woff" | "woff2"
            | "mo" | "po" | "html" | "htm" | "xml" => Category::Documents,
            "zip" | "rar" | "7z" | "tar" | "gz" | "tgz" | "xz" | "bz2" | "zst" | "iso" | "img" | "dmg" | "vhd"
            | "vhdx" | "vmdk" | "qcow2" | "wim" | "esd" | "cab" => Category::Archives,
            "exe" | "dll" | "msi" | "sys" | "so" | "dylib" | "appimage" | "deb" | "rpm" | "apk" | "pak" | "bin"
            | "dat" | "app" | "msix" | "jar" | "vpk" | "pck" | "bundle" | "assets" | "ucas" | "utoc" | "arc"
            | "forge" | "big" | "bsa" | "ba2" | "esp" | "esm" | "gcf" | "uasset" | "umap" => Category::Apps,
            "rs" | "c" | "h" | "cpp" | "hpp" | "cc" | "py" | "js" | "jsx" | "tsx" | "java" | "go" | "rb"
            | "php" | "cs" | "swift" | "kt" | "rlib" | "rmeta" | "o" | "obj" | "a" | "lib" | "pdb" | "class"
            | "wasm" | "json" | "toml" | "yaml" | "yml" | "lock" | "d" | "pyc" | "node" => Category::Code,
            _ => Category::Other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn by_extension() {
        assert_eq!(Category::of("Movie.MKV"), Category::Video);
        assert_eq!(Category::of("photo.heic"), Category::Images);
        assert_eq!(Category::of("setup.exe"), Category::Apps);
        assert_eq!(Category::of("main.rs"), Category::Code);
        assert_eq!(Category::of("README"), Category::Other);
        assert_eq!(Category::of(".bashrc"), Category::Other);
    }
}
