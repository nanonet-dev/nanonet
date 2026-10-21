use std::fs::{self, File, OpenOptions};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};

use nix::errno::Errno;
use nix::mount::{MntFlags, MsFlags, mount, umount2};
use nix::sched::{CloneFlags, setns, unshare};
use nix::sys::wait::{WaitStatus, waitpid};
use nix::unistd::{ForkResult, fork};

use crate::error::{Error, Result};

const DEFAULT_NETNS_DIR: &str = "/run/netns";
const SELF_NETNS: &str = "/proc/self/ns/net";

/// Directory containing persistent network namespace files.
///
/// `/run/netns` is the iproute2-compatible default. The environment override
/// exists so the test suite can run inside an unprivileged user namespace.
pub fn netns_dir() -> PathBuf {
    std::env::var_os("NANONET_NETNS_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_NETNS_DIR))
}

/// A persistent Linux network namespace backed by a bind mount in
/// `/run/netns`.
#[derive(Clone, Debug)]
pub struct Namespace {
    name: String,
    path: PathBuf,
}

impl Namespace {
    pub fn new(name: &str) -> Self {
        Self::at(netns_dir(), name)
    }

    pub fn at(dir: impl AsRef<Path>, name: &str) -> Self {
        Self {
            name: name.to_string(),
            path: dir.as_ref().join(name),
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn exists(&self) -> bool {
        self.path.exists()
    }

    /// Create the namespace and bind-mount it so it survives this process.
    ///
    /// This mirrors `ip netns add`: a short-lived child unshares the network
    /// namespace, bind-mounts `/proc/self/ns/net` onto the target file, and
    /// exits. The parent verifies the child's exit status instead of silently
    /// ignoring failures.
    pub fn create(&self) -> Result<()> {
        if self.exists() {
            return Err(Error::Namespace(format!(
                "namespace '{}' already exists at {}",
                self.name,
                self.path.display()
            )));
        }

        let dir = self
            .path
            .parent()
            .ok_or_else(|| Error::Namespace("netns path has no parent".into()))?;
        fs::create_dir_all(dir)?;
        make_shared(dir)?;

        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&self.path)?;

        match unsafe { fork() } {
            Ok(ForkResult::Parent { child }) => match waitpid(child, None)? {
                WaitStatus::Exited(_, 0) => Ok(()),
                WaitStatus::Exited(_, code) => {
                    let _ = fs::remove_file(&self.path);
                    Err(Error::Namespace(format!(
                        "child creating namespace '{}' exited with status {code}",
                        self.name
                    )))
                }
                WaitStatus::Signaled(_, signal, _) => {
                    let _ = fs::remove_file(&self.path);
                    Err(Error::Namespace(format!(
                        "child creating namespace '{}' was killed by {signal:?}",
                        self.name
                    )))
                }
                status => {
                    let _ = fs::remove_file(&self.path);
                    Err(Error::Namespace(format!(
                        "unexpected child status while creating namespace '{}': {status:?}",
                        self.name
                    )))
                }
            },
            Ok(ForkResult::Child) => {
                let code = match bind_netns(&self.path) {
                    Ok(()) => 0,
                    Err(e) => {
                        eprintln!("nanonet: failed to create namespace '{}': {e}", self.name);
                        1
                    }
                };
                // Do not run the parent's destructors in the child.
                unsafe { libc::_exit(code) };
            }
            Err(e) => {
                let _ = fs::remove_file(&self.path);
                Err(Error::Namespace(format!("fork failed: {e}")))
            }
        }
    }

    pub fn delete(&self) -> Result<()> {
        if !self.exists() {
            return Ok(());
        }
        match umount2(&self.path, MntFlags::MNT_DETACH) {
            Ok(()) | Err(Errno::EINVAL) => {}
            Err(e) => {
                return Err(Error::Namespace(format!(
                    "failed to unmount namespace '{}': {e}",
                    self.name
                )));
            }
        }
        match fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(Error::Namespace(format!(
                "failed to remove namespace file '{}': {e}",
                self.path.display()
            ))),
        }
    }

    /// Enter this namespace for the lifetime of the returned guard.
    ///
    /// `setns` is per-thread. nanonet only performs netlink operations on the
    /// thread that owns the guard, so this remains safe.
    pub fn enter(&self) -> Result<NsGuard> {
        let original = File::open(SELF_NETNS)?;
        let target = File::open(&self.path)?;
        setns(target.as_fd(), CloneFlags::CLONE_NEWNET)?;
        Ok(NsGuard { original })
    }

    /// Open the namespace file, for example to pass as `IFLA_NET_NS_FD`.
    pub fn open(&self) -> Result<File> {
        Ok(File::open(&self.path)?)
    }
}

pub struct NsGuard {
    original: File,
}

impl Drop for NsGuard {
    fn drop(&mut self) {
        if let Err(e) = setns(self.original.as_fd(), CloneFlags::CLONE_NEWNET) {
            tracing::error!("failed to restore root network namespace: {e}");
        }
    }
}

fn bind_netns(path: &Path) -> Result<()> {
    unshare(CloneFlags::CLONE_NEWNET)?;
    mount(
        Some(Path::new(SELF_NETNS)),
        path,
        None::<&str>,
        MsFlags::MS_BIND,
        None::<&str>,
    )?;
    Ok(())
}

/// Make mount propagation shared at `dir` as iproute2 does. Without this the
/// bind mount of `/proc/self/ns/net` may propagate into the host mount
/// namespace.
fn make_shared(dir: &Path) -> Result<()> {
    if mount(
        None::<&str>,
        dir,
        Some(Path::new("none")),
        MsFlags::MS_SHARED | MsFlags::MS_REC,
        None::<&str>,
    )
    .is_ok()
    {
        return Ok(());
    }

    // /run/netns may not be a mount point yet. Bind it to itself recursively,
    // then mark the result shared.
    mount(
        Some(dir),
        dir,
        None::<&str>,
        MsFlags::MS_BIND | MsFlags::MS_REC,
        None::<&str>,
    )?;
    mount(
        None::<&str>,
        dir,
        Some(Path::new("none")),
        MsFlags::MS_SHARED | MsFlags::MS_REC,
        None::<&str>,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn namespace_path_uses_name() {
        let ns = Namespace::new("nanonet-test-ns");
        assert!(ns.path().ends_with("nanonet-test-ns"));
    }
}
