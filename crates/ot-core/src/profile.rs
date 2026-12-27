//! INVESTOR.md — the user's own, human-written profile, the OpenTrading counterpart of CLAUDE.md. Rides the
//! static system prompt, re-read per request so edits apply next turn. Kept apart from agent-written memory.
//!
//! "No file" and "could not read the file" are different answers: a profile that failed to read must never
//! reach the model as "this user has no limits", so the turn is held instead.

use crate::timed::{Limits, disk_reason, is_passing, timed_read, timeout_reason};
use ot_base::paths::Home;
use ot_base::re;
use std::fs;
use std::io;
use std::path::PathBuf;

pub fn profile_file(home: &Home) -> PathBuf {
    home.dir().join("INVESTOR.md")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProfileRead {
    None,
    /// Filtered by [`profile_for_prompt`], not yet escaped.
    Loaded(String),
    Failed {
        file: PathBuf,
        reason: String,
    },
}

pub async fn read_profile(home: &Home, limits: Limits) -> ProfileRead {
    let file = profile_file(home);
    let path = file.clone();
    let once = move || match fs::read(&path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => Ok(None),
        Err(e) => Err(e),
    };
    let reason = match timed_read(once, is_passing, limits).await {
        Some(Ok(None)) => return ProfileRead::None,
        // Text that is not UTF-8 is an error, not text with replacement characters.
        Some(Ok(Some(bytes))) => match String::from_utf8(bytes) {
            Ok(text) => return profile_for_prompt(&text).map_or(ProfileRead::None, ProfileRead::Loaded),
            Err(_) => "nội dung không phải văn bản UTF-8".into(),
        },
        Some(Err(error)) => disk_reason(&error, &file),
        None => timeout_reason(limits.deadline),
    };
    ProfileRead::Failed { file, reason }
}

/// The example lines of the template shipped before examples moved into comments. Never edit.
const OLD_TEMPLATE_EXAMPLES: [&str; 9] = [
    "- Chân dung: (ví dụ: NĐT cá nhân, nghề chính không phải tài chính)",
    "- Khung thời gian nắm giữ: (ví dụ: 6–24 tháng, không lướt sóng)",
    "- Triết lý: (ví dụ: tăng trưởng ở mức giá hợp lý, ưu tiên ROE > 15%)",
    "- (ví dụ: Không margin. Không phái sinh.)",
    "- (ví dụ: Tránh ngành: bất động sản nghỉ dưỡng)",
    "- (ví dụ: Tối đa 10% danh mục cho một mã)",
    "- (ví dụ: Luôn nêu bear case trước bull case.)",
    "- (ví dụ: Khi tôi hỏi về mã đang nắm, giả định tôi đang thiên vị và nói thẳng.)",
    r#"- (ví dụ: Không dùng "nên mua" / "nên bán"; trình bày kịch bản và điều kiện.)"#,
];

/// What of INVESTOR.md goes to the model: comments out (an unclosed one runs to the end), lines equal to an
/// old template example out (an edited one is the user's and stays), then headings left with nothing under
/// them out: an empty "## Ràng buộc" could read as "no limits". None when only headings would be left.
pub fn profile_for_prompt(raw: &str) -> Option<String> {
    let text = re!("(?s)<!--.*?(?:-->|$)")
        .replace_all(ot_base::store::strip_bom(raw), "")
        .replace("\r\n", "\n");
    let lines: Vec<&str> = text
        .split('\n')
        .filter(|l| !OLD_TEMPLATE_EXAMPLES.contains(&l.trim()))
        .collect();
    let level = |line: &str| re!(r"^(#{1,6})\s").captures(line).map(|m| m[1].len());
    // A heading stays when some content line comes before the next heading of the same or a higher level.
    let keep = |i: usize| match level(lines[i]) {
        None => !lines[i].trim().is_empty(),
        Some(own) => lines[i + 1..]
            .iter()
            .take_while(|l| level(l).is_none_or(|next| next > own))
            .any(|l| level(l).is_none() && !l.trim().is_empty()),
    };
    if !(0..lines.len()).any(|i| keep(i) && level(lines[i]).is_none()) {
        return None;
    }
    // Blank lines stay as separators; runs of them (left by what was dropped) shrink to one.
    let kept: Vec<&str> = (0..lines.len())
        .filter(|i| keep(*i) || lines[*i].trim().is_empty())
        .map(|i| if keep(i) { lines[i] } else { "" })
        .collect();
    Some(
        re!(r"\n{3,}")
            .replace_all(&kept.join("\n"), "\n\n")
            .trim()
            .to_owned(),
    )
}

const TEMPLATE: &str = include_str!("investor-template.md");

/// Creates the template if missing. Returns the path and whether it was just created.
pub fn ensure_profile(home: &Home) -> io::Result<(PathBuf, bool)> {
    let file = profile_file(home);
    fs::create_dir_all(home.dir())?;
    let created = fs::File::options().write(true).create_new(true).open(&file);
    match created {
        Ok(mut out) => io::Write::write_all(&mut out, TEMPLATE.as_bytes()).map(|()| (file, true)),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok((file, false)),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn as_before() {
        ot_golden::check_plain("core/profile", "profileForPrompt", |a| {
            profile_for_prompt(a[0].as_str().unwrap()).into()
        });
    }

    #[tokio::test]
    async fn a_file_that_cannot_be_read_is_not_an_empty_one() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(dir.path());
        assert_eq!(read_profile(&home, Limits::default()).await, ProfileRead::None);
        let (file, created) = ensure_profile(&home).unwrap();
        assert!(created && !ensure_profile(&home).unwrap().1);
        // The untouched template says nothing.
        assert_eq!(read_profile(&home, Limits::default()).await, ProfileRead::None);
        fs::write(&file, "\u{feff}- Không margin\r\n").unwrap();
        assert_eq!(
            read_profile(&home, Limits::default()).await,
            ProfileRead::Loaded("- Không margin".into())
        );
        fs::write(&file, [0xff, 0xfe, 0x41]).unwrap();
        let ProfileRead::Failed { reason, .. } = read_profile(&home, Limits::default()).await else {
            panic!()
        };
        assert_eq!(reason, "nội dung không phải văn bản UTF-8");
        fs::remove_file(&file).unwrap();
        fs::create_dir(&file).unwrap();
        assert!(matches!(
            read_profile(&home, Limits::default()).await,
            ProfileRead::Failed { .. }
        ));
    }
}
