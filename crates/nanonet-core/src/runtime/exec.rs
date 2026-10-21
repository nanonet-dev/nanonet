use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::process::{Command, ExitStatus};

use crate::error::{Error, Result};

use super::namespace::Namespace;

/// Attach a soon-to-be-spawned command to a network namespace.
///
/// The returned file descriptor must stay alive until the child has been
/// spawned. Only `setns` runs in `pre_exec`; no allocation occurs there.
pub(crate) fn attach_namespace(process: &mut Command, namespace: &Namespace) -> Result<File> {
    let ns_file = namespace.open()?;
    let ns_fd = ns_file.as_raw_fd();
    unsafe {
        process.pre_exec(move || {
            if libc::setns(ns_fd, libc::CLONE_NEWNET) == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(ns_file)
}

/// Execute an argv-style command inside a persistent namespace.
pub fn run(namespace: &Namespace, program: &str, args: &[String]) -> Result<ExitStatus> {
    if !nix::unistd::geteuid().is_root() {
        return Err(Error::NotRoot);
    }
    let mut process = Command::new(program);
    process.args(args);
    let _ns_file = attach_namespace(&mut process, namespace)?;
    Ok(process.status()?)
}
