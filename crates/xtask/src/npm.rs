//! The npm packages: one per platform with its binary, and `@findahuman/opentrading`, which depends on all of
//! them optionally and runs the matching one with a small Node launcher. npm installs only the package for the
//! machine. No postinstall step: npm 12 blocks those unless the user allows them.

use crate::registry::{Registry, Wait};
use crate::targets::{TARGETS, Target};
use crate::{Done, after, dist, root, run as command, said, system_tar};
use ot_base::build::{NPM_PACKAGE, REPO, VERSION, archive_name};
use ot_base::js::stringify_pretty;
use serde_json::{Map, Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const ABOUT: &str = "Terminal AI harness for researching Vietnamese equities";

fn npm() -> Command {
    Command::new(if cfg!(windows) { "npm.cmd" } else { "npm" })
}

fn package(name: &str, more: Value) -> Value {
    let mut all = json!({ "name": name, "version": VERSION, "license": "Apache-2.0",
        "repository": { "type": "git", "url": format!("git+https://github.com/{REPO}.git") },
        "homepage": format!("https://github.com/{REPO}#readme") });
    if let (Some(all), Value::Object(more)) = (all.as_object_mut(), more) {
        all.extend(more);
    }
    all
}

fn write(dir: &Path, package: &Value) -> Done {
    fs::write(dir.join("package.json"), stringify_pretty(package) + "\n").map_err(said(dir))?;
    fs::copy(root().join("LICENSE"), dir.join("LICENSE"))
        .map(drop)
        .map_err(said(dir))
}

/// The target's binary, from the build folder or a release archive. False when there is none.
fn binary(target: &Target, archives: Option<&Path>, bin: &Path) -> Result<bool, String> {
    let Some(archives) = archives else {
        let built = dist()
            .join(format!("opentrading-{}", target.name))
            .join("bin")
            .join(target.exe());
        return Ok(built.is_file()
            && fs::copy(&built, bin.join(target.exe()))
                .map(|_| true)
                .map_err(said(&built))?);
    };
    let archive = archives.join(archive_name(target.name));
    if !archive.is_file() {
        return Ok(false);
    }
    // GNU tar does not read zip.
    if cfg!(target_os = "linux") && archive.extension().is_some_and(|e| e == "zip") {
        command(
            Command::new("unzip")
                .arg("-q")
                .arg("-o")
                .arg(&archive)
                .arg("-d")
                .arg(bin),
        )?;
    } else {
        command(
            Command::new(system_tar())
                .arg("-xf")
                .arg(&archive)
                .arg("-C")
                .arg(bin),
        )?;
    }
    Ok(bin.join(target.exe()).is_file())
}

#[cfg(unix)]
fn runnable(file: &Path) -> Done {
    fs::set_permissions(file, std::os::unix::fs::PermissionsExt::from_mode(0o755)).map_err(said(file))
}

#[cfg(not(unix))]
fn runnable(_file: &Path) -> Done {
    Ok(())
}

/// The packages' folders, the main one last.
fn make(archives: Option<&Path>, out: &Path) -> Result<Vec<(String, PathBuf)>, String> {
    let _ = fs::remove_dir_all(out);
    let mut packages = Vec::new();
    for target in TARGETS {
        let name = format!("opentrading-{}", target.name);
        let dir = out.join(&name);
        let bin = dir.join("bin");
        fs::create_dir_all(&bin).map_err(said(&bin))?;
        if !binary(target, archives, &bin)? {
            fs::remove_dir_all(&dir).map_err(said(&dir))?;
            continue;
        }
        runnable(&bin.join(target.exe()))?;
        let (os, cpu) = target.node();
        write(
            &dir,
            &package(
                &name,
                json!({ "description": format!("OpenTrading binary for {}", target.name), "os": [os], "cpu": [cpu], "preferUnplugged": true }),
            ),
        )?;
        packages.push((name, dir));
    }
    if packages.is_empty() {
        return Err("no binaries: run cargo xtask build, or give --archives <dir>".into());
    }
    let main = out.join("opentrading");
    let bin = main.join("bin");
    fs::create_dir_all(&bin).map_err(said(&bin))?;
    fs::copy(
        root().join("scripts/npm/launcher.cjs"),
        bin.join("opentrading.cjs"),
    )
    .map_err(said(&bin))?;
    runnable(&bin.join("opentrading.cjs"))?;
    let readme = format!(
        "# OpenTrading\n\n{ABOUT}. See https://github.com/{REPO}#readme\n\n```shell\nnpm i -g {NPM_PACKAGE}\not\n```\n"
    );
    fs::write(main.join("README.md"), readme).map_err(said(&main))?;
    let binaries: Map<String, Value> = packages.iter().map(|p| (p.0.clone(), VERSION.into())).collect();
    write(
        &main,
        &package(
            NPM_PACKAGE,
            json!({ "description": ABOUT, "bin": { "opentrading": "bin/opentrading.cjs", "ot": "bin/opentrading.cjs" },
                "engines": { "node": ">=18" }, "os": ["win32", "darwin", "linux"], "cpu": ["x64", "arm64"], "optionalDependencies": binaries }),
        ),
    )?;
    packages.push((NPM_PACKAGE.into(), main));
    Ok(packages)
}

pub async fn run(args: &[String]) -> Done {
    let out = dist().join("npm");
    let packages = make(after(args, "--archives").map(Path::new), &out)?;
    let publish = args.iter().any(|a| a == "--publish");
    let registry = Registry::default();
    let names = |main: bool| -> Vec<&str> {
        packages
            .iter()
            .map(|p| p.0.as_str())
            .filter(|n| (*n == NPM_PACKAGE) == main)
            .collect()
    };
    for (name, dir) in &packages {
        command(
            npm()
                .args(["pack", "--silent", "--pack-destination"])
                .arg(&out)
                .current_dir(dir),
        )?;
        println!("packed {name}@{VERSION}");
        if !publish {
            continue;
        }
        if name == NPM_PACKAGE {
            // Not only accepted but served: the main package is what users get, so it never points at
            // versions npm still lacks.
            registry.wait_for(&names(false), VERSION, Wait::default()).await?;
        }
        // So that a run that failed half way can be started again.
        if registry.missing(name, VERSION, false).await.is_none() {
            println!("  already on npm: {name}@{VERSION}");
            continue;
        }
        let mut publish = npm();
        publish.args(["publish", "--access", "public"]).current_dir(dir);
        if std::env::var_os("CI").is_some() {
            publish.arg("--provenance");
        }
        command(&mut publish)?;
        println!("  published {name}@{VERSION}");
    }
    if publish {
        registry
            .wait_for(
                &names(true),
                VERSION,
                Wait {
                    latest: true,
                    ..Wait::default()
                },
            )
            .await?;
        // npm falls back to a token without a word when it refuses the workflow's identity.
        for (name, _) in &packages {
            if registry.by_trusted_publisher(name, VERSION).await == Some(false) {
                println!(
                    "::warning::{name}@{VERSION} was published with a token, not by the trusted publisher (docs/release.md)"
                );
            }
        }
    }
    Ok(())
}

/// A publisher that has published nothing within 2 days of being set up expires: right before a release.
pub fn trust(yes: bool) -> Done {
    let mut failed = Vec::new();
    let names = [NPM_PACKAGE.to_owned()]
        .into_iter()
        .chain(TARGETS.iter().map(|t| format!("opentrading-{}", t.name)));
    for name in names {
        let args = [
            "trust",
            "github",
            &name,
            "--file",
            "release.yml",
            "--repo",
            REPO,
            "--allow-publish",
            "--yes",
        ];
        println!("npm {}", args.join(" "));
        if yes {
            // The first one asks for the second factor in the browser: pick "skip for 5 minutes" there.
            if command(npm().args(args)).is_err() {
                failed.push(name);
            }
            std::thread::sleep(std::time::Duration::from_secs(2));
        }
    }
    if failed.is_empty() {
        return Ok(());
    }
    Err(format!(
        "Failed: {}\nOne that already has a publisher: npm trust list <package>, then npm trust revoke <package> --id=<id>.",
        failed.join(", ")
    ))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn packages_from_archives() {
        let (release, out) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        assert!(
            make(Some(release.path()), out.path())
                .unwrap_err()
                .starts_with("no binaries")
        );
        std::fs::write(release.path().join("opentrading"), "x").unwrap();
        for name in ["linux-x64", "linux-arm64"] {
            let archive = release.path().join(archive_name(name));
            command(
                Command::new("tar")
                    .arg("-czf")
                    .arg(archive)
                    .arg("-C")
                    .arg(release.path())
                    .arg("opentrading"),
            )
            .unwrap();
        }
        let made = make(Some(release.path()), out.path()).unwrap();
        let names: Vec<&str> = made.iter().map(|m| m.0.as_str()).collect();
        assert_eq!(
            names,
            ["opentrading-linux-x64", "opentrading-linux-arm64", NPM_PACKAGE]
        );
        let read = |i: usize| -> Value {
            serde_json::from_str(&fs::read_to_string(made[i].1.join("package.json")).unwrap()).unwrap()
        };
        assert_eq!(
            (&read(1)["os"], &read(1)["cpu"]),
            (&json!(["linux"]), &json!(["arm64"]))
        );
        assert_eq!(
            read(2)["optionalDependencies"],
            json!({ "opentrading-linux-x64": VERSION, "opentrading-linux-arm64": VERSION })
        );
        assert_eq!(read(2)["bin"]["ot"], "bin/opentrading.cjs");
        assert!(made[2].1.join("bin/opentrading.cjs").is_file() && made[0].1.join("LICENSE").is_file());
    }
}
