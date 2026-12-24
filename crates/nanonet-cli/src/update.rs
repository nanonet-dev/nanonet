use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use nanonet::Error;

const REPO: &str = "nanonet-dev/nanonet";

/// Download a release binary, verify its checksum, and replace the current executable.
pub fn upgrade(version: Option<&str>, force: bool) -> nanonet::Result<()> {
    if std::env::consts::OS != "linux" {
        return Err(Error::Command(format!(
            "upgrade only supports Linux (detected {})",
            std::env::consts::OS
        )));
    }

    let executable = current_executable()?;
    let tag = match version {
        Some(value) => normalize_tag(value)?,
        None => resolve_latest_tag()?,
    };
    let current_tag = format!("v{}", env!("CARGO_PKG_VERSION"));
    if !force && tag == current_tag {
        println!("*** nanonet {tag} is already installed (use --force to reinstall)");
        return Ok(());
    }

    let arch = release_arch()?;
    let base_url = format!("https://github.com/{REPO}/releases/download/{tag}");
    let staging = StagingDir::new()?;
    let checksums = staging.path().join("SHA256SUMS");

    println!("*** downloading nanonet {tag} ({arch})");
    download(&format!("{base_url}/SHA256SUMS"), &checksums)?;

    let checksum_text = fs::read_to_string(&checksums).map_err(|error| {
        Error::Command(format!(
            "cannot read downloaded {}: {error}",
            checksums.display()
        ))
    })?;
    let (asset, expected) = select_asset(&checksum_text, &tag, arch).ok_or_else(|| {
        Error::Command(format!(
            "release {tag} has no prebuilt binary for {arch} Linux"
        ))
    })?;
    let archive = staging.path().join(&asset);
    download(&format!("{base_url}/{asset}"), &archive)?;
    let actual = sha256_file(&archive)?;
    if !actual.eq_ignore_ascii_case(&expected) {
        return Err(Error::Command(format!(
            "checksum verification failed for {asset}"
        )));
    }

    run_tool(
        Command::new("tar")
            .arg("-xzf")
            .arg(&archive)
            .arg("-C")
            .arg(staging.path()),
        "extracting the release archive",
    )?;
    let new_binary = staging.path().join("nanonet");
    if !new_binary.is_file() {
        return Err(Error::Command(
            "release archive did not contain a nanonet binary".into(),
        ));
    }
    verify_binary(&new_binary, &tag)?;
    replace_executable(&executable, &new_binary)?;

    if current_tag == tag {
        println!("*** reinstalled nanonet {tag} at {}", executable.display());
    } else {
        println!(
            "*** upgraded nanonet {current_tag} -> {tag} at {}",
            executable.display()
        );
    }
    Ok(())
}

/// Remove the current nanonet executable.
pub fn uninstall() -> nanonet::Result<()> {
    let executable = current_executable()?;
    fs::remove_file(&executable).map_err(|error| {
        Error::Command(format!(
            "cannot remove {}: {error} (try running with sudo)",
            executable.display()
        ))
    })?;
    println!("*** removed {}", executable.display());
    println!("*** runtime state and deployed resources were left untouched");
    Ok(())
}

fn current_executable() -> nanonet::Result<PathBuf> {
    std::env::current_exe().map_err(|error| {
        Error::Command(format!("cannot determine current executable path: {error}"))
    })
}

fn normalize_tag(value: &str) -> nanonet::Result<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(Error::Command("release version cannot be empty".into()));
    }
    let tag = if trimmed.starts_with('v') {
        trimmed.to_string()
    } else {
        format!("v{trimmed}")
    };
    let version = &tag[1..];
    if version.is_empty()
        || !version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+'))
    {
        return Err(Error::Command(format!("invalid release version '{value}'")));
    }
    Ok(tag)
}

fn release_arch() -> nanonet::Result<&'static str> {
    match std::env::consts::ARCH {
        arch @ ("x86_64" | "aarch64") => Ok(arch),
        other => Err(Error::Command(format!(
            "unsupported architecture for prebuilt releases: {other}"
        ))),
    }
}

/// Pick the archive for this architecture and its checksum. Releases up to
/// 0.1.5 named archives after the Rust target: 0.1.5 has a static musl build,
/// older ones only a glibc build.
fn select_asset(checksums: &str, tag: &str, arch: &str) -> Option<(String, String)> {
    let short_arch = if arch == "aarch64" { "arm64" } else { arch };
    [
        format!("linux-{short_arch}"),
        format!("{arch}-unknown-linux-musl"),
        format!("{arch}-unknown-linux-gnu"),
    ]
    .into_iter()
    .find_map(|platform| {
        let asset = format!("nanonet-{tag}-{platform}.tar.gz");
        let checksum = checksum_for_asset(checksums, &asset)?;
        Some((asset, checksum))
    })
}

fn resolve_latest_tag() -> nanonet::Result<String> {
    let url = format!("https://github.com/{REPO}/releases/latest");
    let output = Command::new("curl")
        .args(["-fsSL", "-o", "/dev/null", "-w", "%{url_effective}", &url])
        .output()
        .map_err(curl_error)?;
    if !output.status.success() {
        return Err(Error::Command(format!(
            "could not query the latest release: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let effective = String::from_utf8_lossy(&output.stdout);
    let effective = effective.trim().trim_end_matches('/');
    let tag = effective.rsplit('/').next().unwrap_or("");
    if !tag.starts_with('v') || !tag[1..].starts_with(|c: char| c.is_ascii_digit()) {
        return Err(Error::Command(format!(
            "could not determine the latest release tag from '{effective}'"
        )));
    }
    normalize_tag(tag)
}

fn download(url: &str, destination: &Path) -> nanonet::Result<()> {
    let output = Command::new("curl")
        .args(["-fsSL", "--retry", "3", "-o"])
        .arg(destination)
        .arg(url)
        .output()
        .map_err(curl_error)?;
    if !output.status.success() {
        return Err(Error::Command(format!(
            "download failed for {url}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(())
}

fn curl_error(error: std::io::Error) -> Error {
    if error.kind() == std::io::ErrorKind::NotFound {
        Error::Command("upgrade requires curl to be installed".into())
    } else {
        Error::Command(format!("failed to run curl: {error}"))
    }
}

fn run_tool(command: &mut Command, action: &str) -> nanonet::Result<()> {
    let program = command.get_program().to_string_lossy().into_owned();
    let output = command.output().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            Error::Command(format!("{action} requires {program} to be installed"))
        } else {
            Error::Command(format!("failed to run {program}: {error}"))
        }
    })?;
    if !output.status.success() {
        return Err(Error::Command(format!(
            "{action} failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(())
}

fn sha256_file(path: &Path) -> nanonet::Result<String> {
    let output = match Command::new("sha256sum").arg(path).output() {
        Ok(output) => output,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Command::new("shasum")
            .args(["-a", "256"])
            .arg(path)
            .output()
            .map_err(|error| {
                if error.kind() == std::io::ErrorKind::NotFound {
                    Error::Command("upgrade requires sha256sum or shasum to be installed".into())
                } else {
                    Error::Command(format!("failed to run shasum: {error}"))
                }
            })?,
        Err(error) => return Err(Error::Command(format!("failed to run sha256sum: {error}"))),
    };
    if !output.status.success() {
        return Err(Error::Command(format!(
            "checksum calculation failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let hash = text.split_whitespace().next().unwrap_or("");
    if hash.len() != 64 || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(Error::Command(
            "checksum tool returned an invalid SHA-256 digest".into(),
        ));
    }
    Ok(hash.to_ascii_lowercase())
}

fn checksum_for_asset(contents: &str, asset: &str) -> Option<String> {
    for line in contents.lines() {
        let mut parts = line.split_whitespace();
        let Some(hash) = parts.next() else {
            continue;
        };
        let Some(name) = parts.next() else {
            continue;
        };
        let name = name.trim_start_matches('*');
        let basename = Path::new(name).file_name().and_then(OsStr::to_str);
        if basename == Some(asset) {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

fn verify_binary(binary: &Path, tag: &str) -> nanonet::Result<()> {
    let output = Command::new(binary)
        .arg("--version")
        .output()
        .map_err(|error| {
            Error::Command(format!(
                "downloaded binary failed to start on this system: {error}"
            ))
        })?;
    if !output.status.success() {
        return Err(Error::Command(format!(
            "downloaded binary failed its version check: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let version = tag.trim_start_matches('v');
    let stdout = String::from_utf8_lossy(&output.stdout);
    if !stdout.contains(version) {
        return Err(Error::Command(format!(
            "downloaded binary reported unexpected version: {}",
            stdout.trim()
        )));
    }
    Ok(())
}

fn replace_executable(executable: &Path, replacement: &Path) -> nanonet::Result<()> {
    let parent = executable.parent().ok_or_else(|| {
        Error::Command(format!(
            "current executable {} has no parent directory",
            executable.display()
        ))
    })?;
    let staged = parent.join(format!(".nanonet-upgrade-{}.tmp", std::process::id()));
    let result = (|| -> std::io::Result<()> {
        fs::copy(replacement, &staged)?;
        fs::set_permissions(&staged, fs::Permissions::from_mode(0o755))?;
        fs::rename(&staged, executable)?;
        Ok(())
    })();
    if let Err(error) = result {
        let _ = fs::remove_file(&staged);
        return Err(Error::Command(format!(
            "cannot replace {}: {error} (try running with sudo)",
            executable.display()
        )));
    }
    Ok(())
}

struct StagingDir(PathBuf);

impl StagingDir {
    fn new() -> nanonet::Result<Self> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let path =
            std::env::temp_dir().join(format!("nanonet-upgrade-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&path).map_err(|error| {
            Error::Command(format!(
                "cannot create staging directory {}: {error}",
                path.display()
            ))
        })?;
        Ok(Self(path))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for StagingDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksum_matches_basename_and_star_prefix() {
        let contents = "\
aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  dist/nanonet-v0.1.4-x86_64-unknown-linux-gnu.tar.gz
bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb *other.tar.gz
";
        assert_eq!(
            checksum_for_asset(contents, "nanonet-v0.1.4-x86_64-unknown-linux-gnu.tar.gz"),
            Some("a".repeat(64))
        );
        assert_eq!(
            checksum_for_asset(contents, "other.tar.gz"),
            Some("b".repeat(64))
        );
        assert_eq!(checksum_for_asset(contents, "missing.tar.gz"), None);
    }

    #[test]
    fn selects_current_and_older_archive_names() {
        let line = |fill: &str, platform: &str| {
            format!("{}  nanonet-v1.0.0-{platform}.tar.gz\n", fill.repeat(64))
        };
        let select = |sums: &str, arch: &str| select_asset(sums, "v1.0.0", arch);
        let found = |fill: &str, platform: &str| {
            Some((format!("nanonet-v1.0.0-{platform}.tar.gz"), fill.repeat(64)))
        };

        let current = line("a", "linux-arm64") + &line("b", "linux-x86_64");
        assert_eq!(select(&current, "aarch64"), found("a", "linux-arm64"));
        assert_eq!(select(&current, "x86_64"), found("b", "linux-x86_64"));

        // 0.1.5 has both names; older releases only the gnu one.
        let gnu = line("c", "aarch64-unknown-linux-gnu");
        let both = format!("{gnu}{}", line("d", "aarch64-unknown-linux-musl"));
        assert_eq!(
            select(&both, "aarch64"),
            found("d", "aarch64-unknown-linux-musl")
        );
        assert_eq!(
            select(&gnu, "aarch64"),
            found("c", "aarch64-unknown-linux-gnu")
        );
        assert_eq!(select(&both, "x86_64"), None);
    }

    #[test]
    fn normalizes_release_tags() {
        assert_eq!(normalize_tag("0.1.4").unwrap(), "v0.1.4");
        assert_eq!(normalize_tag(" v0.1.4 ").unwrap(), "v0.1.4");
        assert!(normalize_tag("").is_err());
        assert!(normalize_tag("v../../bad").is_err());
    }
}
