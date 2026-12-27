//! The images a user sent, kept next to the session so `--resume` gives them back to the model.
//!
//! The JSONL line keeps a text placeholder, so an older build and any reader of the file see what they saw
//! before; the line's `images` names each image by its sha256 in `<session>.images/`. Loading puts the image
//! back where its placeholder is; a missing or altered file leaves the placeholder. Images in tool results
//! are not kept. `sessions.images: false` in config.json turns this off.

use crate::messages::parts;
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use ot_base::store::{Privacy, write_file};
use ot_llm::message::{Content, ImagePart, Media, Message, Part, Role, Source};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};

pub const IMAGE_MAX_BYTES: usize = 10 * 1024 * 1024;
pub const SESSION_IMAGES_MAX_BYTES: u64 = 50 * 1024 * 1024;

/// One image of one stored line: the message it is in (0 for a `message` line) and its part.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageRef {
    pub message: usize,
    pub part: usize,
    pub sha256: String,
    pub media_type: String,
}

/// An image of a turn, not yet on disk.
#[derive(Clone, Debug)]
pub struct Pending {
    pub image: ImageRef,
    pub bytes: Vec<u8>,
}

/// `2026/09/<id>.jsonl` → `2026/09/<id>.images`.
pub fn images_dir(session_file: &str) -> String {
    format!(
        "{}.images",
        session_file.strip_suffix(".jsonl").unwrap_or(session_file)
    )
}

fn file_of(dir: &Path, image: &ImageRef) -> PathBuf {
    let ext = match image.media_type.to_lowercase().as_str() {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        _ => "img",
    };
    dir.join(format!("{}.{ext}", image.sha256))
}

fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// The user's images, in order. A picture by URL is not something we hold.
pub fn user_images(messages: &[Message]) -> Vec<Pending> {
    let mut out = Vec::new();
    for (message, m) in messages.iter().enumerate().filter(|(_, m)| m.role == Role::User) {
        for (part, p) in parts(m).iter().enumerate() {
            let (data, media_type) = match p {
                Part::Image(p) => (&p.image, p.media_type.as_deref().unwrap_or("image/png")),
                Part::File(p) if p.media_type.starts_with("image/") => (&p.data, p.media_type.as_str()),
                _ => continue,
            };
            let Some(Media {
                source: Source::Data(data),
                ..
            }) = Media::read(data, media_type)
            else {
                continue;
            };
            let text: String = data.split_whitespace().collect();
            let Ok(bytes) = BASE64_STANDARD.decode(text) else {
                continue;
            };
            if !bytes.is_empty() && bytes.len() <= IMAGE_MAX_BYTES {
                let image = ImageRef {
                    message,
                    part,
                    sha256: hash(&bytes),
                    media_type: media_type.into(),
                };
                out.push(Pending { image, bytes });
            }
        }
    }
    out
}

/// What the session's image folder already holds.
pub fn stored_bytes(dir: &Path) -> u64 {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    entries.filter_map(|e| Some(e.metadata().ok()?.len())).sum()
}

/// Writes the images not on disk yet, within `room` bytes. Returns the refs of those stored (now or before)
/// and the bytes written. A write that fails leaves that image a placeholder, never the turn unsaved.
pub fn write_images(dir: &Path, images: &[Pending], mut room: u64) -> (Vec<ImageRef>, u64) {
    let (mut refs, before) = (Vec::new(), room);
    if images.is_empty() || private_dir(dir).is_err() {
        return (refs, 0);
    }
    for Pending { image, bytes } in images {
        let file = file_of(dir, image);
        let size = bytes.len() as u64;
        if fs::metadata(&file).is_ok_and(|m| m.is_file() && m.len() == size) {
            refs.push(image.clone());
        } else if size <= room && write_file(&file, bytes, Privacy::Secret).is_ok() {
            room -= size;
            refs.push(image.clone());
        }
    }
    (refs, before - room)
}

fn private_dir(dir: &Path) -> std::io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

/// Puts stored images back in place of their placeholders. A ref whose file is gone or altered, or whose part
/// is not a placeholder any more, is skipped.
pub fn restore_images(messages: &mut [Message], refs: &Value, dir: &Path) {
    for image in refs.as_array().into_iter().flatten() {
        let Ok(image) = ImageRef::deserialize(image) else {
            continue;
        };
        // The name goes into a path: only a hash may.
        if image.sha256.len() != 64
            || !image
                .sha256
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            continue;
        }
        let message = messages.get_mut(image.message).filter(|m| m.role == Role::User);
        let Some(Content::Parts(parts)) = message.map(|m| &mut m.content) else {
            continue;
        };
        let Some(placeholder @ Part::Text(_)) = parts.get_mut(image.part) else {
            continue;
        };
        let bytes = fs::read(file_of(dir, &image))
            .ok()
            .filter(|bytes| hash(bytes) == image.sha256);
        if let Some(bytes) = bytes {
            *placeholder = Part::Image(ImagePart {
                image: BASE64_STANDARD.encode(bytes).into(),
                media_type: Some(image.media_type),
                provider_options: None,
                extra: Map::new(),
            });
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::{calls, check_plain, plain};
    use serde_json::json;

    #[test]
    fn as_before() {
        let module = "core/session/images";
        check_plain(module, "imagesDirOf", |a| {
            images_dir(a[0].as_str().unwrap()).into()
        });
        for case in calls(module, "userImages") {
            let messages: Vec<Message> = serde_json::from_value(plain(&case.args[0])).unwrap();
            // 0.7.0 missed the pictures it sent itself, as files.
            if messages
                .iter()
                .flat_map(parts)
                .any(|p| matches!(p, Part::File(_)))
            {
                continue;
            }
            let mut want = plain(&case.outcome.unwrap());
            for image in want.as_array_mut().unwrap() {
                image.as_object_mut().unwrap().shift_remove("bytes");
            }
            assert_eq!(
                json!(
                    user_images(&messages)
                        .into_iter()
                        .map(|p| p.image)
                        .collect::<Vec<_>>()
                ),
                want
            );
        }
    }
}
