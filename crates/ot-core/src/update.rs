//! New versions: what is installed, what the latest release is, and putting a new binary in place. A release
//! stays a draft until every channel has it, so the latest one is never a version npm lacks.

use ot_base::build::{NPM_PACKAGE, REPO, archive_name};
use ot_base::{Home, js, re};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const CHECK_EVERY: i64 = 24 * 3_600_000;
/// An update's work folder this old belongs to one that ended.
const STALE: Duration = Duration::from_secs(3600);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Install {
    Source,
    /// npm owns the files, so npm updates them.
    Npm,
    /// By the install script, or copied by hand: replaced in place.
    Binary {
        dir: PathBuf,
        target: String,
    },
}

impl Install {
    /// `target`: none for a build from source.
    pub fn of(exe: &Path, target: Option<&str>) -> Self {
        let Some(target) = target else {
            return Self::Source;
        };
        if exe
            .to_string_lossy()
            .split(['/', '\\'])
            .any(|part| part == "node_modules")
        {
            return Self::Npm;
        }
        Self::Binary {
            dir: exe.parent().unwrap_or(Path::new(".")).to_owned(),
            target: target.to_owned(),
        }
    }
}

/// Of `x.y.z`; a leading v and what follows a dash do not count.
pub fn compare(a: &str, b: &str) -> Ordering {
    let parts = |v: &str| -> Vec<u64> {
        let v = v
            .trim_start_matches('v')
            .split('-')
            .next()
            .unwrap_or_default()
            .to_owned();
        let mut parts: Vec<u64> = v.split('.').map(|n| n.parse().unwrap_or(0)).collect();
        parts.resize(3, 0);
        parts
    };
    parts(a).cmp(&parts(b))
}

/// Where versions and files are asked for. Tests, and a local copy of a release, put others in.
#[derive(Clone, Debug)]
pub struct Channel {
    pub github: String,
    pub npm: String,
    /// Holds the archives and SHA256SUMS; none: the release's own page.
    pub files: Option<String>,
}

impl Default for Channel {
    fn default() -> Self {
        Self {
            github: format!("https://api.github.com/repos/{REPO}/releases/latest"),
            npm: format!(
                "https://registry.npmjs.org/{}/latest",
                NPM_PACKAGE.replace('/', "%2f")
            ),
            files: std::env::var("OPENTRADING_RELEASE_BASE")
                .ok()
                .filter(|b| !b.is_empty()),
        }
    }
}

/// The innermost reason: the outer ones only repeat the address.
fn cause(error: &reqwest::Error) -> String {
    let mut inner: &dyn std::error::Error = error;
    while let Some(source) = inner.source() {
        inner = source;
    }
    inner.to_string()
}

async fn get(url: &str, wait: u64) -> Result<Vec<u8>, String> {
    let request = ot_llm::client::http().get(url).timeout(Duration::from_secs(wait));
    let reply = request.send().await.map_err(|e| cause(&e))?;
    if !reply.status().is_success() {
        return Err(format!("HTTP {}", reply.status().as_u16()));
    }
    Ok(reply.bytes().await.map_err(|e| cause(&e))?.to_vec())
}

impl Channel {
    /// The newest version for this kind of install.
    pub async fn latest(&self, install: &Install) -> Result<String, String> {
        let (name, url, field) = match install {
            Install::Npm => ("npm registry", &self.npm, "version"),
            _ => ("GitHub releases", &self.github, "tag_name"),
        };
        let body = get(url, 10).await.map_err(|e| format!("{name}: {e}"))?;
        let body: Value = js::parse_bytes(&body).map_err(|e| format!("{name}: {e}"))?;
        let version = body[field].as_str().unwrap_or_default().trim_start_matches('v');
        if version.is_empty() {
            Err(format!("{name}: no {field}"))
        } else {
            Ok(version.to_owned())
        }
    }

    /// The newer version, if there is one. Asks the network at most once a day; no network is no news.
    pub async fn check(&self, home: &Home, current: &str, install: &Install, now: i64) -> Option<String> {
        let file = cache_file(home);
        let known = cached(home).filter(|(at, _)| (0..CHECK_EVERY).contains(&(now - at)));
        let latest = match known {
            Some((_, latest)) => latest,
            None => {
                let latest = self.latest(install).await.ok()?;
                let _ = fs::create_dir_all(file.parent()?);
                let _ = fs::write(&file, json!({ "checkedAt": now, "latest": latest }).to_string());
                latest
            }
        };
        (compare(&latest, current) == Ordering::Greater).then_some(latest)
    }

    /// Downloads the archive, checks it, and puts what it holds in the place of `<dir>/opentrading`, and of
    /// its `ot` when there is one. Nothing changes unless every step before that went well. Returns the new
    /// binary's own version line.
    pub async fn apply(&self, dir: &Path, target: &str, version: &str) -> Result<String, String> {
        let base = self
            .files
            .clone()
            .unwrap_or_else(|| format!("https://github.com/{REPO}/releases/download/v{version}"));
        let base = base.trim_end_matches('/');
        let archive = archive_name(target);
        let download = async |name: &str| {
            let wrong = |e| format!("tải {name} thất bại: {e} ({base})");
            get(&format!("{base}/{name}"), 300).await.map_err(wrong)
        };
        let data = download(&archive).await?;
        let sums = download("SHA256SUMS").await?;
        let sums = String::from_utf8_lossy(&sums).into_owned();
        let line = |l: &str| {
            let mut words = l.split_whitespace();
            Some((
                words.next()?.to_lowercase(),
                words.next()?.trim_start_matches('*').to_owned(),
            ))
        };
        let wanted = sums.lines().filter_map(line).find(|l| l.1 == archive);
        let wanted = wanted.ok_or_else(|| format!("SHA256SUMS không có {archive}"))?.0;
        let found = ot_base::hex(Sha256::digest(&data));
        if found != wanted {
            return Err(format!("sai checksum {archive}: cần {wanted}, nhận {found}"));
        }
        // Inside the install folder, so that the last step stays on one disk.
        let work = dir.join(format!(".update-{}", ot_base::unique_id()));
        let place = |e: io::Error| format!("không ghi được vào {}: {e}", dir.display());
        fs::create_dir(&work).map_err(place)?;
        let result = unpack(&work, &archive, &data, version)
            .await
            .and_then(|(fresh, line)| {
                swap(dir, &fresh).map_err(place)?;
                Ok(line)
            });
        // Windows can hold a file that just ran for a moment. A cleanup never turns an update into a failure:
        // what is left goes at a later start.
        for wait in 1..=8 {
            if fs::remove_dir_all(&work).is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100 * wait)).await;
        }
        result
    }
}

const EXE: &str = if cfg!(windows) {
    "opentrading.exe"
} else {
    "opentrading"
};
const ALIAS: &str = if cfg!(windows) { "ot.exe" } else { "ot" };

async fn unpack(work: &Path, archive: &str, data: &[u8], version: &str) -> Result<(PathBuf, String), String> {
    let said = |e: io::Error| e.to_string();
    let (file, out) = (work.join(archive), work.join("x"));
    fs::write(&file, data).map_err(said)?;
    fs::create_dir(&out).map_err(said)?;
    // Windows' own reads zip; Git's on PATH does not.
    let tar = if cfg!(windows) {
        PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()))
            .join("System32")
            .join("tar.exe")
    } else {
        "tar".into()
    };
    let run = tokio::process::Command::new(tar)
        .arg("-xf")
        .arg(&file)
        .arg("-C")
        .arg(&out)
        .output()
        .await
        .map_err(said)?;
    if !run.status.success() {
        return Err(format!(
            "giải nén {archive} thất bại: {}",
            String::from_utf8_lossy(&run.stderr).trim()
        ));
    }
    let fresh = out.join(EXE);
    if !fresh.is_file() {
        return Err(format!("{archive} không có {EXE}"));
    }
    #[cfg(unix)]
    fs::set_permissions(&fresh, std::os::unix::fs::PermissionsExt::from_mode(0o755)).map_err(said)?;
    let run = tokio::process::Command::new(&fresh)
        .arg("--version")
        .output()
        .await;
    let run = run.map_err(|e| format!("bản mới không chạy được: {e}"))?;
    if !run.status.success() {
        return Err(format!(
            "bản mới không chạy được: {}",
            String::from_utf8_lossy(&run.stderr).trim()
        ));
    }
    let line = String::from_utf8_lossy(&run.stdout)
        .lines()
        .next()
        .unwrap_or_default()
        .trim()
        .to_owned();
    if !line.contains(version) {
        return Err(format!("bản tải về báo \"{line}\", không phải {version}"));
    }
    Ok((fresh, line))
}

fn exists(file: &Path) -> bool {
    file.symlink_metadata().is_ok()
}

#[cfg(unix)]
fn swap(dir: &Path, fresh: &Path) -> io::Result<()> {
    // A running program keeps the file it started from.
    fs::rename(fresh, dir.join(EXE))?;
    let alias = dir.join(ALIAS);
    if exists(&alias) && !alias.is_symlink() {
        fs::remove_file(&alias)?;
        std::os::unix::fs::symlink(EXE, &alias)?;
    }
    Ok(())
}

/// A running program, and every link to it, can be renamed but not overwritten: they go aside first.
#[cfg(windows)]
fn swap(dir: &Path, fresh: &Path) -> io::Result<()> {
    let (exe, alias) = (dir.join(EXE), dir.join(ALIAS));
    let has_alias = exists(&alias);
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut put = || {
        for file in [Some(&exe), has_alias.then_some(&alias)]
            .into_iter()
            .flatten()
            .filter(|f| exists(f))
        {
            let old = free_name(file);
            fs::rename(file, &old)?;
            moved.push((file.clone(), old));
        }
        fs::copy(fresh, &exe)?;
        if has_alias && fs::hard_link(&exe, &alias).is_err() {
            fs::copy(&exe, &alias)?;
        }
        Ok(())
    };
    let result: io::Result<()> = put();
    if result.is_err() {
        for (file, old) in moved {
            let _ = fs::remove_file(&file);
            let _ = fs::rename(old, file);
        }
    }
    result
}

#[cfg(windows)]
fn free_name(file: &Path) -> PathBuf {
    let old = PathBuf::from(format!("{}.old", file.display()));
    if !exists(&old) || fs::remove_file(&old).is_ok() {
        return old;
    }
    // Still running since an earlier update.
    let now = jiff::Timestamp::now().as_millisecond();
    PathBuf::from(format!("{}.{now}.old", file.display()))
}

/// What a Windows update left, as it was running then. The folder can hold the user's own files: only names
/// the updater gives are its.
pub fn remove_leftovers(dir: &Path) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let (path, name) = (entry.path(), entry.file_name().to_string_lossy().into_owned());
        let Ok(info) = entry.metadata() else {
            continue;
        };
        if info.is_file() && re!(r"(?i)^(opentrading|ot)\.exe(\.[0-9]+)?\.old$").is_match(&name) {
            let _ = fs::remove_file(path);
        } else if info.is_dir() && name.starts_with(".update-") {
            let age = info
                .modified()
                .ok()
                .and_then(|at| SystemTime::now().duration_since(at).ok());
            if age.is_some_and(|age| age > STALE) {
                let _ = fs::remove_dir_all(path);
            }
        }
    }
}

fn cache_file(home: &Home) -> PathBuf {
    home.dir().join("cache").join("update.json")
}

fn cached(home: &Home) -> Option<(i64, String)> {
    let cache: Value = js::parse_bytes(&fs::read(cache_file(home)).ok()?).ok()?;
    Some((
        cache["checkedAt"].as_f64()? as i64,
        cache["latest"].as_str()?.to_owned(),
    ))
}

/// What the last check found, without the network.
pub fn known_latest(home: &Home) -> Option<String> {
    cached(home).map(|c| c.1)
}

/// Off with `update.check` in the settings or OPENTRADING_DISABLE_UPDATE_CHECK.
pub fn wants_checks(config: &ot_base::config::Config) -> bool {
    config.flag("update.check") != Some(false)
        && std::env::var_os("OPENTRADING_DISABLE_UPDATE_CHECK").is_none_or(|v| v.is_empty())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const TARGET: &str = if cfg!(windows) {
        "windows-x64"
    } else if cfg!(target_os = "macos") {
        "darwin-arm64"
    } else {
        "linux-x64"
    };

    /// Serves files by the last part of the path, and counts.
    async fn serve(files: Vec<(&'static str, Vec<u8>)>) -> (Channel, Arc<Mutex<Vec<String>>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(Vec::new()));
        let seen = asked.clone();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    if socket.read_buf(&mut request).await.unwrap_or(0) == 0 {
                        break;
                    }
                }
                let path = String::from_utf8_lossy(&request)
                    .split(' ')
                    .nth(1)
                    .unwrap_or_default()
                    .to_owned();
                let name = path.rsplit('/').next().unwrap_or_default().to_owned();
                seen.lock().unwrap().push(path);
                let found = files
                    .iter()
                    .find(|f| f.0 == name || (f.0 == "ARCHIVE" && name == archive_name(TARGET)));
                let (status, body) = found.map_or(("404 Not Found", &[][..]), |f| ("200 OK", &f.1));
                let head = format!(
                    "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                );
                let _ = socket.write_all(&[head.as_bytes(), body].concat()).await;
            }
        });
        let channel = Channel {
            github: format!("{base}/github"),
            npm: format!("{base}/npm"),
            files: Some(format!("{base}/rel/")),
        };
        (channel, asked)
    }

    #[test]
    fn versions_and_installs() {
        assert_eq!(compare("0.10.0", "0.9.9"), Ordering::Greater);
        assert_eq!(compare("v1.2.3", "1.2.3-rc.1"), Ordering::Equal);
        assert_eq!(compare("1.2", "1.2.1"), Ordering::Less);
        let of = |exe: &str| Install::of(Path::new(exe), Some("linux-x64"));
        assert_eq!(Install::of(Path::new("/x/opentrading"), None), Install::Source);
        assert_eq!(
            of("/usr/lib/node_modules/opentrading-linux-x64/bin/opentrading"),
            Install::Npm
        );
        assert_eq!(
            of("C:\\npm\\node_modules\\opentrading\\bin\\opentrading.exe"),
            Install::Npm
        );
        assert_eq!(
            of("/home/a/.opentrading/bin/opentrading"),
            Install::Binary {
                dir: "/home/a/.opentrading/bin".into(),
                target: "linux-x64".into()
            }
        );
        assert_eq!(archive_name("linux-arm64"), "opentrading-linux-arm64.tar.gz");
        assert_eq!(
            archive_name("windows-x64-baseline"),
            "opentrading-windows-x64-baseline.zip"
        );
    }

    #[tokio::test]
    async fn asks_once_a_day_and_never_fails() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(dir.path());
        let (channel, asked) = serve(vec![
            ("github", b"{\"tag_name\":\"v0.3.0\"}".to_vec()),
            ("npm", b"{\"version\":\"0.4.0\"}".to_vec()),
        ])
        .await;
        let binary = Install::of(Path::new("/x/opentrading"), Some(TARGET));
        let (hour, now) = (3_600_000, 1_800_000_000_000);
        assert_eq!(
            channel.check(&home, "0.2.0", &binary, now).await.as_deref(),
            Some("0.3.0")
        );
        assert_eq!(channel.check(&home, "0.3.0", &binary, now + hour).await, None);
        assert_eq!(
            (asked.lock().unwrap().len(), known_latest(&home).as_deref()),
            (1, Some("0.3.0"))
        );
        channel.check(&home, "0.2.0", &binary, now + 25 * hour).await;
        assert_eq!(asked.lock().unwrap().len(), 2);
        assert_eq!(channel.latest(&Install::Npm).await.unwrap(), "0.4.0");
        let gone = Channel {
            github: "http://127.0.0.1:9/x".into(),
            ..channel
        };
        assert_eq!(gone.check(&home, "0.2.0", &binary, now + 60 * hour).await, None);
    }

    /// An install folder with an old binary and its alias.
    fn folder() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(EXE), "old").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(EXE, dir.path().join(ALIAS)).unwrap();
        #[cfg(windows)]
        fs::hard_link(dir.path().join(EXE), dir.path().join(ALIAS)).unwrap();
        dir
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_new_binary_takes_the_place_of_the_old() {
        let stage = tempfile::tempdir().unwrap();
        fs::write(
            stage.path().join(EXE),
            "#!/bin/sh\necho 'opentrading 0.9.0 (abc)'\n",
        )
        .unwrap();
        let file = stage.path().join("a");
        let made = std::process::Command::new("tar")
            .arg("-czf")
            .arg(&file)
            .arg("-C")
            .arg(stage.path())
            .arg(EXE)
            .status()
            .unwrap();
        assert!(made.success());
        let data = fs::read(file).unwrap();
        let sums = format!(
            "{}  {}\n",
            ot_base::hex(Sha256::digest(&data)),
            archive_name(TARGET)
        );
        let (channel, asked) = serve(vec![
            ("ARCHIVE", data.clone()),
            ("SHA256SUMS", sums.clone().into_bytes()),
        ])
        .await;
        let dir = folder();
        let line = channel.apply(dir.path(), TARGET, "0.9.0").await.unwrap();
        assert_eq!(line, "opentrading 0.9.0 (abc)");
        assert_eq!(asked.lock().unwrap()[0], format!("/rel/{}", archive_name(TARGET)));
        assert!(
            fs::read_to_string(dir.path().join(ALIAS))
                .unwrap()
                .contains("0.9.0")
        );
        assert_eq!(names(dir.path()), [EXE, ALIAS]);

        // Nothing changes when anything is wrong.
        let dir = folder();
        let wrong = channel.apply(dir.path(), TARGET, "0.8.0").await.unwrap_err();
        assert!(wrong.contains("không phải 0.8.0"), "{wrong}");
        let (bad, _) = serve(vec![
            ("ARCHIVE", [data, vec![0]].concat()),
            ("SHA256SUMS", sums.into_bytes()),
        ])
        .await;
        assert!(
            bad.apply(dir.path(), TARGET, "0.9.0")
                .await
                .unwrap_err()
                .contains("sai checksum")
        );
        let (none, _) = serve(Vec::new()).await;
        assert!(
            none.apply(dir.path(), TARGET, "0.9.0")
                .await
                .unwrap_err()
                .contains("HTTP 404")
        );
        assert_eq!(
            (
                names(dir.path()),
                fs::read_to_string(dir.path().join(EXE)).unwrap().as_str()
            ),
            (vec![EXE.to_owned(), ALIAS.to_owned()], "old")
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_new_binary_takes_the_place_of_the_old() {
        let (dir, stage) = (folder(), tempfile::tempdir().unwrap());
        let fresh = stage.path().join("new");
        fs::write(&fresh, "new").unwrap();
        swap(dir.path(), &fresh).unwrap();
        assert_eq!(fs::read_to_string(dir.path().join(ALIAS)).unwrap(), "new");
        assert_eq!(
            names(dir.path()),
            ["opentrading.exe", "opentrading.exe.old", "ot.exe", "ot.exe.old"]
        );
        remove_leftovers(dir.path());
        assert_eq!(names(dir.path()), ["opentrading.exe", "ot.exe"]);
        // A failure puts the old ones back.
        assert!(swap(dir.path(), &stage.path().join("none")).is_err());
        assert_eq!(fs::read_to_string(dir.path().join(ALIAS)).unwrap(), "new");
    }

    #[test]
    fn only_its_own_leftovers_go() {
        let dir = tempfile::tempdir().unwrap();
        let mine = ["opentrading.exe.old", "ot.exe.old", "ot.exe.1730000000.old"];
        let theirs = ["notes.old", "ot.old", "opentrading.1730000000.old", "a.bak"];
        for name in mine.iter().chain(&theirs) {
            fs::write(dir.path().join(name), "x").unwrap();
        }
        for name in [".update-fresh", ".update-stale", "folder.old"] {
            fs::create_dir(dir.path().join(name)).unwrap();
        }
        #[cfg(unix)]
        fs::File::open(dir.path().join(".update-stale"))
            .unwrap()
            .set_modified(SystemTime::now() - 2 * STALE)
            .unwrap();
        remove_leftovers(dir.path());
        let left = names(dir.path());
        assert!(
            theirs
                .iter()
                .chain(&["folder.old", ".update-fresh"])
                .all(|n| left.iter().any(|l| l == n)),
            "{left:?}"
        );
        assert!(!left.iter().any(|l| mine.contains(&l.as_str())));
        assert_eq!(left.iter().any(|l| l == ".update-stale"), cfg!(windows));
    }
}
