//! What this build is, and where its releases are.

/// CI builds a "next" version to try an update from end to end.
pub const VERSION: &str = match option_env!("OPENTRADING_BUILD_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};
pub const REPO: &str = "FinDaHuman/OpenTrading";
/// The unscoped name was refused as too close to "opentracing".
pub const NPM_PACKAGE: &str = "@findahuman/opentrading";

/// "opentrading-linux-x64.tar.gz".
pub fn archive_name(target: &str) -> String {
    let kind = if target.starts_with("linux-") {
        "tar.gz"
    } else {
        "zip"
    };
    format!("opentrading-{target}.{kind}")
}
