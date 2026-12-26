//! A picture for the model: from the clipboard, or a file whose path was pasted or dropped.

use crate::clipboard::quiet;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ot_core::tools::def::Image;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

/// The strictest provider takes 5 MB of base64.
pub const MAX_BASE64: usize = 5 * 1024 * 1024;
const TARGET: usize = 3_932_160;
const MAX_SIDE: u32 = 2000;

/// By the first bytes: the extension can lie.
fn kind(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', ..] => Some("image/gif"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("image/webp"),
        _ => None,
    }
}

fn image(bytes: &[u8]) -> Option<Image> {
    Some(Image {
        data: STANDARD.encode(bytes),
        media_type: kind(bytes)?.into(),
    })
}

/// The path of a picture, when that is all the text is: quoted, as an address, or with `\ ` for spaces.
pub fn path_in(text: &str, windows: bool) -> Option<PathBuf> {
    let text = text.trim();
    if text.is_empty() || text.contains('\n') {
        return None;
    }
    let text = text.strip_prefix("& ").unwrap_or(text);
    let quoted = ['"', '\'']
        .iter()
        .find_map(|q| text.strip_prefix(*q)?.strip_suffix(*q));
    let mut path = quoted.unwrap_or(text).to_owned();
    if let Some(rest) = path.strip_prefix("file://") {
        let decoded = decode(rest);
        path = if windows {
            decoded.strip_prefix('/').unwrap_or(&decoded).to_owned()
        } else {
            decoded
        };
    } else if !windows && quoted.is_none() {
        path = ot_base::re!(r"\\(.)").replace_all(&path, "$1").into_owned();
    }
    let is_picture = ot_base::re!(r"(?i)\.(png|jpe?g|gif|webp)$").is_match(&path);
    let absolute = if windows {
        ot_base::re!(r"^([A-Za-z]:[\\/]|\\\\)").is_match(&path)
    } else {
        path.starts_with('/')
    };
    (is_picture && absolute).then(|| path.into())
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(bytes.len()), 0);
    while i < bytes.len() {
        let code = text
            .get(i + 1..i + 3)
            .filter(|_| bytes[i] == b'%')
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(code.unwrap_or(bytes[i]));
        i += if code.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

async fn output(program: &str, args: &[&str]) -> Option<Vec<u8>> {
    let mut command = quiet(program);
    let run = command.args(args).stdout(Stdio::piped()).output();
    let done = tokio::time::timeout(Duration::from_secs(15), run)
        .await
        .ok()?
        .ok()?;
    done.status.success().then_some(done.stdout)
}

/// PowerShell reads the clipboard or a file, shrinks it, and prints its type and base64. Windows brings all
/// this needs.
async fn windows(file: Option<&Path>) -> Option<Image> {
    let load = file.map_or_else(
        || "Add-Type -AssemblyName System.Windows.Forms; $img = [System.Windows.Forms.Clipboard]::GetImage(); if (-not $img) { exit 3 }".to_owned(),
        |f| format!("$img = [System.Drawing.Image]::FromFile('{}')", f.display().to_string().replace('\'', "''")),
    );
    let script = [
        "Add-Type -AssemblyName System.Drawing".to_owned(),
        load,
        format!("$scale = [Math]::Min(1.0, {MAX_SIDE} / [Math]::Max($img.Width, $img.Height))"),
        "if ($scale -lt 1.0) { $w = [int]($img.Width * $scale); $h = [int]($img.Height * $scale); $bmp = New-Object System.Drawing.Bitmap $w, $h; $g = [System.Drawing.Graphics]::FromImage($bmp); $g.InterpolationMode = 'HighQualityBicubic'; $g.DrawImage($img, 0, 0, $w, $h); $g.Dispose(); $img = $bmp }".into(),
        "$ms = New-Object System.IO.MemoryStream; $img.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png); $mime = 'image/png'".into(),
        format!("if ($ms.Length -gt {TARGET}) {{ $ms = New-Object System.IO.MemoryStream; $codec = [System.Drawing.Imaging.ImageCodecInfo]::GetImageEncoders() | Where-Object {{ $_.MimeType -eq 'image/jpeg' }}; $p = New-Object System.Drawing.Imaging.EncoderParameters 1; $p.Param[0] = New-Object System.Drawing.Imaging.EncoderParameter ([System.Drawing.Imaging.Encoder]::Quality), 85L; $img.Save($ms, $codec, $p); $mime = 'image/jpeg' }}"),
        "[Console]::Out.Write($mime + \"`n\" + [Convert]::ToBase64String($ms.ToArray()))".into(),
    ]
    .join("; ");
    let out = output(
        "powershell.exe",
        &["-NonInteractive", "-NoProfile", "-STA", "-Command", &script],
    )
    .await?;
    let text = String::from_utf8(out).ok()?;
    let (mime, data) = text.trim().split_once('\n')?;
    Some(Image {
        media_type: Some(mime.trim()).filter(|m| m.starts_with("image/"))?.into(),
        data: data.trim().into(),
    })
}

pub async fn from_clipboard() -> Option<Image> {
    if cfg!(windows) {
        return windows(None).await;
    }
    if cfg!(target_os = "macos") {
        let file = std::env::temp_dir().join(format!("opentrading-{}.png", ot_base::unique_id()));
        let path = file.display().to_string();
        let script = format!(
            "set f to open for access POSIX file \"{path}\" with write permission\nset eof f to 0\nwrite (the clipboard as «class PNGf») to f\nclose access f"
        );
        let found = output("osascript", &["-e", &script]).await.is_some();
        if found {
            output("sips", &["-Z", &MAX_SIDE.to_string(), &path]).await;
        }
        let picture = tokio::fs::read(&file)
            .await
            .ok()
            .filter(|_| found)
            .and_then(|b| image(&b));
        let _ = tokio::fs::remove_file(&file).await;
        return picture;
    }
    for (program, args) in [
        ("wl-paste", &["--no-newline", "--type", "image/png"][..]),
        ("xclip", &["-selection", "clipboard", "-t", "image/png", "-o"][..]),
    ] {
        if let Some(picture) = output(program, args).await.and_then(|b| image(&b)) {
            return Some(picture);
        }
    }
    None
}

pub async fn from_file(path: &Path) -> Option<Image> {
    let bytes = tokio::fs::read(path).await.ok()?;
    let picture = image(&bytes)?;
    if bytes.len() > TARGET && cfg!(windows) {
        return windows(Some(path)).await.or(Some(picture));
    }
    Some(picture)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn pictures() {
        ot_golden::check_plain("tui/prompt/image", "imagePath", |a| {
            let windows = a.get(1).and_then(|p| p.as_str()) == Some("win32");
            path_in(a[0].as_str().unwrap(), windows)
                .map(|p| p.to_string_lossy().into_owned())
                .into()
        });
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.png");
        std::fs::write(&file, b"\x89PNG...").unwrap();
        assert_eq!(from_file(&file).await.unwrap().media_type, "image/png");
        std::fs::write(&file, b"khong phai anh").unwrap();
        assert!(from_file(&file).await.is_none());
    }
}
