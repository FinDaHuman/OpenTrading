//! `opentrading update`.

use crate::fail;
use ot_base::build::{NPM_PACKAGE, VERSION};
use ot_core::update::{Channel, Install, compare};
use std::process::ExitCode;

const HELP: &str = "opentrading update [phiên bản] [--check]

  opentrading update            cập nhật lên bản mới nhất
  opentrading update 0.3.0      cài đúng bản đó (cả bản cũ hơn)
  opentrading update --check    chỉ xem có bản mới không

  Cài bằng npm: in lệnh npm để chạy. Chạy từ mã nguồn: git pull && cargo build --release.
  Tắt thông báo bản mới trong TUI: /config, hoặc OPENTRADING_DISABLE_UPDATE_CHECK=1.
";

struct Setup {
    install: Install,
    channel: Channel,
}

#[derive(Debug, PartialEq, Eq)]
enum Step {
    Say(String),
    /// Download and put in place.
    Take(String),
}

/// What the arguments ask for. The error is a whole message.
async fn plan(args: &[String], setup: &Setup) -> Result<Step, String> {
    let (mut check, mut wanted) = (false, None);
    for arg in args {
        match arg.as_str() {
            "-h" | "--help" => return Ok(Step::Say(HELP.into())),
            "--check" => check = true,
            _ if wanted.is_none()
                && ot_base::re!(r"^v?[0-9]+\.[0-9]+\.[0-9]+([-+][0-9A-Za-z_.]+)?$").is_match(arg) =>
            {
                wanted = Some(arg.trim_start_matches('v').to_owned());
            }
            _ => return Err(format!("Không hiểu \"{arg}\". Xem: opentrading update --help")),
        }
    }
    if setup.install == Install::Source {
        return Ok(Step::Say("Bạn đang chạy OpenTrading từ mã nguồn: cập nhật bằng `git pull && cargo build --release` trong thư mục repo.\n".into()));
    }
    let latest = match &wanted {
        Some(version) => version.clone(),
        None => setup.channel.latest(&setup.install).await.map_err(|e| kept(&e))?,
    };
    if wanted.is_none() && !compare(&latest, VERSION).is_gt() {
        return Ok(Step::Say(format!("Đang dùng bản mới nhất ({VERSION}).\n")));
    }
    if setup.install == Install::Npm {
        // npm replaces the folder this runs from, which Windows refuses while it runs.
        let tag = wanted.as_deref().unwrap_or("latest");
        return Ok(Step::Say(format!(
            "Có OpenTrading {latest} (đang dùng {VERSION}). Cài bằng npm nên cập nhật bằng:\n\n  npm i -g {NPM_PACKAGE}@{tag}\n"
        )));
    }
    if check {
        return Ok(Step::Say(format!(
            "Có OpenTrading {latest} (đang dùng {VERSION}). Chạy: opentrading update\n"
        )));
    }
    Ok(Step::Take(latest))
}

fn kept(error: &str) -> String {
    format!("Không cập nhật được: {error}\nBản đang dùng ({VERSION}) vẫn giữ nguyên.")
}

pub async fn run(args: &[String]) -> ExitCode {
    let setup = Setup {
        install: crate::install(),
        channel: Channel::default(),
    };
    let version = match plan(args, &setup).await {
        Ok(Step::Take(version)) => version,
        Ok(Step::Say(text)) => {
            print!("{text}");
            return ExitCode::SUCCESS;
        }
        Err(message) => return fail(&message),
    };
    let Install::Binary { dir, target } = &setup.install else {
        return ExitCode::SUCCESS;
    };
    println!("Đang tải OpenTrading {version} cho {target}…");
    match setup.channel.apply(dir, target, &version).await {
        Ok(line) => {
            println!("Đã cập nhật: {line}. Mở lại OpenTrading để dùng bản mới.");
            ExitCode::SUCCESS
        }
        Err(error) => fail(&kept(&error)),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn setup(install: Install) -> Setup {
        let nowhere = "http://127.0.0.1:9/x".to_owned();
        Setup {
            install,
            channel: Channel {
                github: nowhere.clone(),
                npm: nowhere.clone(),
                files: Some(nowhere),
            },
        }
    }

    #[tokio::test]
    async fn each_kind_of_install() {
        let said = async |install: Install, args: &[&str]| {
            let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
            plan(&args, &setup(install)).await
        };
        let binary = || Install::Binary {
            dir: "/x".into(),
            target: "linux-x64".into(),
        };
        let text = |step: Result<Step, String>| {
            if let Ok(Step::Say(text)) = step {
                text
            } else {
                panic!("{step:?}")
            }
        };
        assert!(text(said(Install::Source, &[]).await).contains("git pull"));
        assert!(
            text(said(Install::Npm, &["99.1.0"]).await).contains("npm i -g @findahuman/opentrading@99.1.0")
        );
        assert!(text(said(binary(), &["--check", "v99.1.0"]).await).contains("Có OpenTrading 99.1.0"));
        // An older one is installed too, without asking the network.
        assert_eq!(said(binary(), &["v0.1.0"]).await, Ok(Step::Take("0.1.0".into())));
        assert!(
            said(binary(), &["--yolo"])
                .await
                .unwrap_err()
                .contains("Không hiểu \"--yolo\"")
        );
        assert!(said(binary(), &[]).await.unwrap_err().contains("vẫn giữ nguyên"));
    }
}
