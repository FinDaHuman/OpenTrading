//! Reading and writing text the way the file was: Windows PowerShell 5.1 writes UTF-16LE with a BOM, Notepad
//! may add a UTF-8 BOM, Excel exports CRLF. The edit tools write back in the same encoding and line endings.

use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decoded {
    pub text: String,
    pub encoding: Encoding,
    /// Most of the file's lines end in CRLF.
    pub crlf: bool,
}

const UTF8_BOM: [u8; 3] = [0xef, 0xbb, 0xbf];
const LE_BOM: [u8; 2] = [0xff, 0xfe];
const BE_BOM: [u8; 2] = [0xfe, 0xff];

fn utf16(bytes: &[u8], unit: fn([u8; 2]) -> u16) -> String {
    let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|b| unit(*b)).collect();
    String::from_utf16_lossy(&units)
}

pub fn decode(bytes: &[u8]) -> Decoded {
    let (text, encoding) = if let Some(rest) = bytes.strip_prefix(&UTF8_BOM) {
        (String::from_utf8_lossy(rest).into_owned(), Encoding::Utf8Bom)
    } else if let Some(rest) = bytes.strip_prefix(&LE_BOM) {
        (utf16(rest, u16::from_le_bytes), Encoding::Utf16Le)
    } else if let Some(rest) = bytes.strip_prefix(&BE_BOM) {
        (utf16(rest, u16::from_be_bytes), Encoding::Utf16Be)
    } else {
        (String::from_utf8_lossy(bytes).into_owned(), Encoding::Utf8)
    };
    let crlf = text.matches("\r\n").count();
    let lf = text.matches('\n').count() - crlf;
    Decoded {
        crlf: crlf > lf,
        text,
        encoding,
    }
}

pub fn encode(text: &str, encoding: Encoding) -> Vec<u8> {
    match encoding {
        Encoding::Utf8 => text.into(),
        Encoding::Utf8Bom => [&UTF8_BOM, text.as_bytes()].concat(),
        Encoding::Utf16Le => LE_BOM
            .into_iter()
            .chain(text.encode_utf16().flat_map(u16::to_le_bytes))
            .collect(),
        Encoding::Utf16Be => BE_BOM
            .into_iter()
            .chain(text.encode_utf16().flat_map(u16::to_be_bytes))
            .collect(),
    }
}

const BINARY_EXT: &str = " zip gz tgz bz2 xz 7z rar tar exe dll so dylib bin msi iso dmg class jar war wasm pyc pyo o a lib obj db sqlite sqlite3 mdb accdb doc xls ppt pptx odt ods mp3 mp4 m4a wav flac ogg avi mov mkv webm bmp ico tif tiff psd ttf otf woff woff2 eot parquet feather pkl pickle npy npz h5 ";

/// Binary by extension, or by content: a NUL byte or more than 30% control characters in the first 4 KB.
/// UTF-16 text has NULs, so a BOM marks it as text.
pub fn is_binary(file: &Path, bytes: &[u8]) -> bool {
    let ext = file
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if !ext.is_empty() && BINARY_EXT.contains(&format!(" {ext} ")) {
        return true;
    }
    if bytes.starts_with(&LE_BOM) || bytes.starts_with(&BE_BOM) {
        return false;
    }
    let head = &bytes[..bytes.len().min(4096)];
    let control = head.iter().filter(|b| matches!(b, 1..9 | 14..32)).count();
    head.contains(&0) || control * 10 > head.len() * 3
}

/// Lines without their endings; a final newline does not add an empty line.
pub fn split_lines(text: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = text.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    let last = lines.len();
    let ended = text.ends_with('\n');
    lines
        .into_iter()
        .enumerate()
        .map(|(i, line)| {
            if i + 1 < last || ended {
                line.strip_suffix('\r').unwrap_or(line)
            } else {
                line
            }
        })
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn as_before() {
        ot_golden::check_plain("core/fs/text", "splitLines", |a| {
            split_lines(a[0].as_str().unwrap()).into()
        });
    }

    #[test]
    fn every_encoding_goes_round() {
        for encoding in [
            Encoding::Utf8,
            Encoding::Utf8Bom,
            Encoding::Utf16Le,
            Encoding::Utf16Be,
        ] {
            let bytes = encode("Giá 📈\r\nhai\r\n", encoding);
            let got = decode(&bytes);
            assert_eq!(
                (got.text.as_str(), got.encoding, got.crlf),
                ("Giá 📈\r\nhai\r\n", encoding, true)
            );
            assert!(!is_binary(Path::new("a.txt"), &bytes));
        }
        assert!(is_binary(Path::new("a.txt"), b"a\0b") && is_binary(Path::new("a.XLS"), b"a"));
        assert!(!is_binary(Path::new("a"), b""));
    }
}
