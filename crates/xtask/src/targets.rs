//! The platforms a release ships.

use std::process::Command;

pub struct Target {
    /// In the archive's name, and what `--version` says.
    pub name: &'static str,
    pub triple: &'static str,
}

const fn target(name: &'static str, triple: &'static str) -> Target {
    Target { name, triple }
}

/// The plain x64 builds and the baseline ones are the same code, made for every x64 processor. Both names stay:
/// the installers, npm and the updaters of earlier versions ask for either.
pub const TARGETS: &[Target] = &[
    target("windows-x64", "x86_64-pc-windows-msvc"),
    target("windows-x64-baseline", "x86_64-pc-windows-msvc"),
    target("windows-arm64", "aarch64-pc-windows-msvc"),
    target("linux-x64", "x86_64-unknown-linux-gnu"),
    target("linux-x64-baseline", "x86_64-unknown-linux-gnu"),
    target("linux-arm64", "aarch64-unknown-linux-gnu"),
    target("darwin-x64", "x86_64-apple-darwin"),
    target("darwin-x64-baseline", "x86_64-apple-darwin"),
    target("darwin-arm64", "aarch64-apple-darwin"),
];

/// Old enough for CentOS 7 and everything after it.
const GLIBC: &str = "2.17";

impl Target {
    pub fn exe(&self) -> &'static str {
        if self.name.starts_with("windows") {
            "opentrading.exe"
        } else {
            "opentrading"
        }
    }

    /// It runs on this machine.
    pub fn is_here(&self) -> bool {
        let os = match std::env::consts::OS {
            "macos" => "apple-darwin",
            "windows" => "windows-msvc",
            _ => "linux-gnu",
        };
        self.triple.starts_with(std::env::consts::ARCH) && self.triple.ends_with(os)
    }

    pub fn cargo(&self) -> Command {
        let mut cargo = Command::new("cargo");
        // zig brings an old glibc: a binary linked to this machine's would not start on older ones.
        if self.triple.ends_with("linux-gnu") {
            cargo.args(["zigbuild", "--target", &format!("{}.{GLIBC}", self.triple)]);
        } else {
            cargo.args(["build", "--target", self.triple]);
        }
        cargo.args([
            "--release",
            "--locked",
            "--package",
            "opentrading",
            "--bin",
            "opentrading",
        ]);
        cargo
    }

    /// Node's names for the system and the processor.
    pub fn node(&self) -> (&'static str, &'static str) {
        let os = match self.name.split('-').next() {
            Some("windows") => "win32",
            Some("darwin") => "darwin",
            _ => "linux",
        };
        (
            os,
            if self.name.contains("arm64") {
                "arm64"
            } else {
                "x64"
            },
        )
    }
}
