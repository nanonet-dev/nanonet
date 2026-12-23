//! Per-host CPU limits using cgroup v2.
//!
//! A lab with limited hosts owns one directory under the base cgroup, holding
//! one child cgroup per limited host. A small index file in the lab's namespace
//! directory maps hosts to their cgroups, so commands started from another
//! process (`nanonet exec`) are limited too.

use std::fs::{self, File, OpenOptions};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::config::HostConfig;
use crate::error::{Error, Result};

use super::namespace::Namespace;

const CGROUP_ROOT: &str = "/sys/fs/cgroup";
const DEFAULT_BASE: &str = "/sys/fs/cgroup/nanonet";
const INDEX_FILE: &str = ".cgroups";
/// Keeps host names from colliding with kernel files such as `cpu.max`.
const HOST_PREFIX: &str = "host-";
const PERIOD_US: u64 = 100_000;
const REMOVE_TIMEOUT: Duration = Duration::from_secs(2);

/// Path of the cgroup that will hold a lab's hosts. Nothing is created.
pub(crate) fn lab_path(netns_dir: &Path) -> PathBuf {
    let base = base_override().unwrap_or_else(|| PathBuf::from(DEFAULT_BASE));
    base.join(netns_dir.file_name().unwrap_or_default())
}

/// Create a cgroup for every host with a CPU limit.
pub(crate) fn create(lab: &Path, netns_dir: &Path, hosts: &[HostConfig]) -> Result<()> {
    let base = lab
        .parent()
        .ok_or_else(|| Error::Config(format!("invalid cgroup path '{}'", lab.display())))?;
    if base_override().is_none() {
        if !Path::new(CGROUP_ROOT).join("cgroup.controllers").exists() {
            return Err(Error::Unsupported(format!(
                "host CPU limits require cgroup v2 mounted at {CGROUP_ROOT}"
            )));
        }
        enable_cpu(Path::new(CGROUP_ROOT))?;
        fs::create_dir_all(base).map_err(|e| setup_error("create", base, e))?;
    }
    enable_cpu(base)?;
    fs::create_dir(lab).map_err(|e| setup_error("create", lab, e))?;
    enable_cpu(lab)?;

    let mut index = String::new();
    for host in hosts {
        let Some(cpu) = host.cpu() else {
            continue;
        };
        let path = lab.join(format!("{HOST_PREFIX}{}", host.name()));
        fs::create_dir(&path).map_err(|e| setup_error("create", &path, e))?;
        let limit = path.join("cpu.max");
        fs::write(&limit, cpu_max(cpu)).map_err(|e| setup_error("write", &limit, e))?;
        index.push_str(&format!("{}\n", path.display()));
    }
    fs::create_dir_all(netns_dir)?;
    fs::write(netns_dir.join(INDEX_FILE), index)?;
    Ok(())
}

/// Open `cgroup.procs` of the host's cgroup, or `None` for unlimited hosts.
///
/// A limited host whose cgroup cannot be opened is an error: running the
/// command without its limit would silently invalidate an experiment.
pub(crate) fn open_procs(namespace: &Namespace) -> Result<Option<File>> {
    let Some(dir) = namespace.path().parent() else {
        return Ok(None);
    };
    let index = match fs::read_to_string(dir.join(INDEX_FILE)) {
        Ok(index) => index,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let Some(path) = find_host(&index, namespace.name()) else {
        return Ok(None);
    };
    let procs = path.join("cgroup.procs");
    let file = OpenOptions::new()
        .write(true)
        .open(&procs)
        .map_err(|e| setup_error("open", &procs, e))?;
    Ok(Some(file))
}

pub(crate) fn remove_index(netns_dir: &Path) {
    let _ = fs::remove_file(netns_dir.join(INDEX_FILE));
}

/// Kill what is left in a lab's host cgroups and remove them. Idempotent.
pub(crate) fn remove(lab: &Path) -> Result<()> {
    let entries = match fs::read_dir(lab) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    for entry in entries {
        let entry = entry?;
        if entry.file_type()?.is_dir()
            && entry.file_name().to_string_lossy().starts_with(HOST_PREFIX)
        {
            // Missing before Linux 5.14; processes in the host's network
            // namespace have already been killed by then.
            let _ = fs::write(entry.path().join("cgroup.kill"), "1");
            remove_dir(&entry.path())?;
        }
    }
    remove_dir(lab)
}

/// Killed processes leave their cgroup asynchronously, so retry while busy.
fn remove_dir(path: &Path) -> Result<()> {
    let deadline = Instant::now() + REMOVE_TIMEOUT;
    loop {
        match fs::remove_dir(path) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            Err(e) if e.kind() == ErrorKind::ResourceBusy && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => return Err(setup_error("remove", path, e)),
        }
    }
}

fn base_override() -> Option<PathBuf> {
    std::env::var_os("NANONET_CGROUP_DIR").map(PathBuf::from)
}

/// Let children of `dir` use the CPU controller.
fn enable_cpu(dir: &Path) -> Result<()> {
    let control = dir.join("cgroup.subtree_control");
    let enabled = fs::read_to_string(&control).map_err(|e| setup_error("read", &control, e))?;
    if enabled.split_whitespace().any(|name| name == "cpu") {
        return Ok(());
    }
    fs::write(&control, "+cpu").map_err(|e| setup_error("write", &control, e))
}

fn setup_error(action: &str, path: &Path, error: std::io::Error) -> Error {
    Error::Command(format!(
        "host CPU limits: cannot {action} '{}': {error}; this needs root or a delegated cgroup \
         in NANONET_CGROUP_DIR (see \"CPU limits\" in docs/operations.md)",
        path.display()
    ))
}

fn cpu_max(cpu: f64) -> String {
    format!("{} {PERIOD_US}", (cpu * PERIOD_US as f64).round() as u64)
}

fn find_host(index: &str, host: &str) -> Option<PathBuf> {
    index.lines().map(Path::new).find_map(|path| {
        let name = path.file_name()?.to_str()?.strip_prefix(HOST_PREFIX)?;
        (name == host).then(|| path.to_path_buf())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_cpu_max() {
        assert_eq!(cpu_max(0.5), "50000 100000");
        assert_eq!(cpu_max(2.0), "200000 100000");
        assert_eq!(cpu_max(0.01), "1000 100000");
    }

    #[test]
    fn finds_exact_host_in_index() {
        let index = "/cg/lab/host-h10\n/cg/lab/host-h1\n";
        assert_eq!(
            find_host(index, "h1"),
            Some(PathBuf::from("/cg/lab/host-h1"))
        );
        assert_eq!(find_host(index, "h2"), None);
    }
}
