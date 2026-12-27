//! `cargo xtask <what>`: the steps of a release, for the workflows and for trying one here.

mod npm;
mod registry;
#[cfg(test)]
mod repo;
mod targets;

use ot_base::build::{VERSION, archive_name};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};
use targets::{TARGETS, Target};

type Done = Result<(), String>;

const HELP: &str = "cargo xtask <what>

  build [--targets a,b]        release binaries into dist/opentrading-<target>/bin (default: this machine's)
  package                      those as archives in dist/release
  checksums [dir]              SHA256SUMS over the archives of a folder (default: dist/release)
  notes <version>              its part of CHANGELOG.md
  tag <vX.Y.Z>                 fails unless the tag is this version and the changelog has it
  npm [--archives dir] [--publish]
                               the npm packages in dist/npm
  trust [--yes]                make release.yml their trusted publisher (prints the commands without --yes)
  serve [dir] [port]           a local copy of a release, for OPENTRADING_RELEASE_BASE
";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn dist() -> PathBuf {
    root().join("dist")
}

fn run(command: &mut Command) -> Done {
    let shown = format!("{command:?}");
    let status = command.status().map_err(|e| format!("{shown}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{shown}: {status}"))
    }
}

fn said<E: std::fmt::Display>(at: &Path) -> impl Fn(E) -> String {
    let at = at.display().to_string();
    move |e| format!("{at}: {e}")
}

/// The value after a flag.
fn after<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.iter().skip_while(|a| *a != flag).nth(1).map(String::as_str)
}

fn build(args: &[String]) -> Done {
    let wanted: Vec<&Target> = match after(args, "--targets") {
        Some(names) => names
            .split(',')
            .map(|name| {
                TARGETS
                    .iter()
                    .find(|t| t.name == name)
                    .ok_or_else(|| format!("unknown target {name}"))
            })
            .collect::<Result<_, _>>()?,
        None => TARGETS
            .iter()
            .filter(|t| t.is_here() && !t.name.ends_with("-baseline"))
            .collect(),
    };
    let commit = Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .current_dir(root())
        .output();
    let commit = commit
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_default();
    for target in wanted {
        println!("building {}", target.name);
        run(target
            .cargo()
            .current_dir(root())
            .env("OPENTRADING_COMMIT", &commit)
            .env("OPENTRADING_TARGET", target.name))?;
        let bin = dist().join(format!("opentrading-{}", target.name)).join("bin");
        fs::create_dir_all(&bin).map_err(said(&bin))?;
        let exe = bin.join(target.exe());
        let made = root()
            .join("target")
            .join(target.triple)
            .join("release")
            .join(target.exe());
        fs::copy(&made, &exe).map_err(said(&made))?;
        if target.is_here() {
            let home = dist().join(".smoke-home");
            for flag in ["--version", "--self-check"] {
                run(Command::new(&exe).arg(flag).env("OPENTRADING_HOME", &home))?;
            }
            let _ = fs::remove_dir_all(home);
        }
    }
    Ok(())
}

/// Windows' own tar writes zip; Git's on PATH does not.
fn system_tar() -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()))
            .join("System32")
            .join("tar.exe")
    } else {
        "tar".into()
    }
}

fn package() -> Done {
    let out = dist().join("release");
    fs::create_dir_all(&out).map_err(said(&out))?;
    let mut count = 0;
    for target in TARGETS {
        let bin = dist().join(format!("opentrading-{}", target.name)).join("bin");
        if !bin.join(target.exe()).is_file() {
            continue;
        }
        let archive = out.join(archive_name(target.name));
        let _ = fs::remove_file(&archive);
        let mut command = if cfg!(windows) {
            let mut tar = Command::new(system_tar());
            tar.arg("-a")
                .arg("-cf")
                .arg(&archive)
                .arg("-C")
                .arg(&bin)
                .arg(target.exe());
            tar
        } else if archive.extension().is_some_and(|e| e == "gz") {
            let mut tar = Command::new("tar");
            tar.arg("-czf")
                .arg(&archive)
                .arg("-C")
                .arg(&bin)
                .arg(target.exe());
            tar
        } else {
            let mut zip = Command::new("zip");
            zip.arg("-j").arg("-q").arg(&archive).arg(bin.join(target.exe()));
            zip
        };
        run(&mut command)?;
        println!("packed {}", archive_name(target.name));
        count += 1;
    }
    if count == 0 {
        Err("nothing to pack: run cargo xtask build first".into())
    } else {
        Ok(())
    }
}

fn checksums(dir: &Path) -> Done {
    let mut names: Vec<String> = fs::read_dir(dir)
        .map_err(said(dir))?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("opentrading-"))
        .collect();
    names.sort();
    if names.is_empty() {
        return Err(format!("no opentrading-* archives in {}", dir.display()));
    }
    let mut text = String::new();
    for name in names {
        let data = fs::read(dir.join(&name)).map_err(said(dir))?;
        text += &format!("{}  {name}\n", ot_base::hex(Sha256::digest(data)));
    }
    print!("{text}");
    fs::write(dir.join("SHA256SUMS"), text).map_err(said(dir))
}

fn notes(changelog: &str, version: &str) -> Option<String> {
    let rest = changelog
        .split_once(&format!("\n## [{version}]"))?
        .1
        .split_once('\n')?
        .1;
    let end = rest.find("\n## [").unwrap_or(rest.len());
    Some(rest[..end].trim().to_owned()).filter(|n| !n.is_empty())
}

fn release_notes(version: &str) -> Result<String, String> {
    let file = root().join("CHANGELOG.md");
    let text = fs::read_to_string(&file)
        .map_err(said(&file))?
        .replace("\r\n", "\n");
    notes(&text, version)
        .ok_or_else(|| format!("CHANGELOG.md has no \"## [{version}]\" section, or it is empty"))
}

fn tag(tag: &str) -> Done {
    if tag != format!("v{VERSION}") {
        return Err(format!("tag {tag} is not the version in Cargo.toml, {VERSION}"));
    }
    release_notes(VERSION).map(drop)
}

/// Serves the files of one folder by name.
async fn serve(dir: PathBuf, port: u16) -> Done {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .map_err(|e| e.to_string())?;
    println!("serving {} on http://127.0.0.1:{port}", dir.display());
    loop {
        let (mut socket, _) = listener.accept().await.map_err(|e| e.to_string())?;
        let dir = dir.clone();
        tokio::spawn(async move {
            let mut request = Vec::new();
            while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                if socket.read_buf(&mut request).await.unwrap_or(0) == 0 {
                    return;
                }
            }
            let line = String::from_utf8_lossy(&request)
                .lines()
                .next()
                .unwrap_or_default()
                .to_owned();
            let name = line
                .split(' ')
                .nth(1)
                .unwrap_or_default()
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .to_owned();
            let found = if name.is_empty() || name.contains(['\\', '%']) || name == ".." {
                None
            } else {
                tokio::fs::read(dir.join(name)).await.ok()
            };
            let status = if found.is_some() {
                "200 OK"
            } else {
                "404 Not Found"
            };
            let body = found.unwrap_or_default();
            let head = format!(
                "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                body.len()
            );
            let _ = socket.write_all(head.as_bytes()).await;
            if !line.starts_with("HEAD ") {
                let _ = socket.write_all(&body).await;
            }
            let _ = socket.shutdown().await;
        });
    }
}

async fn go(args: &[String]) -> Done {
    let folder = |i: usize| args.get(i).map_or_else(|| dist().join("release"), PathBuf::from);
    match args.first().map(String::as_str) {
        Some("build") => build(&args[1..]),
        Some("package") => package(),
        Some("checksums") => checksums(&folder(1)),
        Some("notes") => {
            let version = args.get(1).ok_or("which version?")?;
            println!("{}", release_notes(version.trim_start_matches('v'))?);
            Ok(())
        }
        Some("tag") => tag(args.get(1).ok_or("which tag?")?),
        Some("npm") => npm::run(&args[1..]).await,
        Some("trust") => npm::trust(args.iter().any(|a| a == "--yes")),
        Some("serve") => {
            serve(
                folder(1),
                args.get(2).and_then(|p| p.parse().ok()).unwrap_or(8765),
            )
            .await
        }
        _ => {
            print!("{HELP}");
            Ok(())
        }
    }
}

#[tokio::main]
async fn main() -> std::process::ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match go(&args).await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_versions_notes() {
        let log = "# Changelog\n\n## [Unreleased]\n\n## [0.8.0] — 2026-12-28\n\n### Added\n- Rust\n\n## [0.7.0]\n- old\n";
        assert_eq!(notes(log, "0.8.0").as_deref(), Some("### Added\n- Rust"));
        assert_eq!(notes(log, "0.7.0").as_deref(), Some("- old"));
        assert_eq!((notes(log, "Unreleased"), notes(log, "0.9.0")), (None, None));
    }

    #[test]
    fn sums_as_the_installers_read_them() {
        let dir = tempfile::tempdir().unwrap();
        assert!(checksums(dir.path()).is_err());
        fs::write(dir.path().join("opentrading-b.zip"), "b").unwrap();
        fs::write(dir.path().join("opentrading-a.tar.gz"), "a").unwrap();
        fs::write(dir.path().join("other"), "x").unwrap();
        checksums(dir.path()).unwrap();
        let text = fs::read_to_string(dir.path().join("SHA256SUMS")).unwrap();
        assert_eq!(
            text,
            "ca978112ca1bbdcafac231b39a23dc4da786eff8147c4e72b9807785afee48bb  opentrading-a.tar.gz\n3e23e8160039594a33894f6564e1b1348bbd7a0088d42c4acb73eeaed59c009d  opentrading-b.zip\n"
        );
    }

    /// What users of every earlier version ask for by name.
    #[test]
    fn the_nine_archives() {
        let mut names: Vec<String> = TARGETS.iter().map(|t| archive_name(t.name)).collect();
        names.sort();
        assert_eq!(
            names,
            [
                "opentrading-darwin-arm64.zip",
                "opentrading-darwin-x64-baseline.zip",
                "opentrading-darwin-x64.zip",
                "opentrading-linux-arm64.tar.gz",
                "opentrading-linux-x64-baseline.tar.gz",
                "opentrading-linux-x64.tar.gz",
                "opentrading-windows-arm64.zip",
                "opentrading-windows-x64-baseline.zip",
                "opentrading-windows-x64.zip",
            ]
        );
    }
}
