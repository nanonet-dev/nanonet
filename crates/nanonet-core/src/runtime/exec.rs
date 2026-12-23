use std::ffi::{CStr, CString};
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::process::CommandExt;
use std::process::{Command, ExitStatus};

use crate::error::{Error, Result};

use super::cgroup;
use super::hosts;
use super::namespace::Namespace;

/// Attach a soon-to-be-spawned command to a network namespace.
///
/// If the deployment has a hosts file, the command also gets a private mount
/// namespace where that file covers `/etc/hosts`, so node names resolve. The
/// machine's own `/etc/hosts` is never modified.
///
/// Hosts with a CPU limit also place the command in their cgroup.
///
/// The returned file descriptor must stay alive until the child has been
/// spawned. Only raw syscalls run in `pre_exec`; no allocation occurs there.
pub(crate) fn attach_namespace(process: &mut Command, namespace: &Namespace) -> Result<File> {
    let ns_file = namespace.open()?;
    let ns_fd = ns_file.as_raw_fd();
    let hosts_file = hosts::path_for(namespace)
        .filter(|path| path.is_file())
        .and_then(|path| CString::new(path.into_os_string().into_vec()).ok());
    let mut cgroup_procs = cgroup::open_procs(namespace)?;
    unsafe {
        process.pre_exec(move || {
            if let Some(procs) = &mut cgroup_procs {
                // "0" moves the calling process.
                procs.write_all(b"0")?;
            }
            if libc::setns(ns_fd, libc::CLONE_NEWNET) == -1 {
                return Err(io::Error::last_os_error());
            }
            if let Some(hosts_file) = &hosts_file {
                // Best effort: without it only name resolution is lost.
                mount_hosts_file(hosts_file);
            }
            Ok(())
        });
    }
    Ok(ns_file)
}

/// Cover `/etc/hosts` in a new mount namespace. Async-signal-safe.
fn mount_hosts_file(hosts_file: &CStr) {
    unsafe {
        // The bind mount must only happen once propagation back to the parent
        // mount namespace is disabled. Slave mode still receives unmounts, so
        // long-running commands do not pin the machine's mounts.
        if libc::unshare(libc::CLONE_NEWNS) == 0
            && libc::mount(
                c"none".as_ptr(),
                c"/".as_ptr(),
                std::ptr::null(),
                libc::MS_REC | libc::MS_SLAVE,
                std::ptr::null(),
            ) == 0
        {
            libc::mount(
                hosts_file.as_ptr(),
                c"/etc/hosts".as_ptr(),
                std::ptr::null(),
                libc::MS_BIND,
                std::ptr::null(),
            );
        }
    }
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
