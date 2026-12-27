//! Ctrl-C behaviour of the interactive shell, driven through a real terminal.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

const CTRL_C: &str = "\x03";
const PROMPT: &str = "nanonet> ";

struct Terminal {
    child: Child,
    master: File,
    output: Receiver<Vec<u8>>,
    pending: String,
}

impl Terminal {
    fn spawn(mut command: Command) -> Self {
        let (mut master, mut slave) = (0, 0);
        let result = unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        assert_eq!(result, 0, "openpty failed");
        let (master, slave) = unsafe {
            libc::fcntl(master, libc::F_SETFD, libc::FD_CLOEXEC);
            (File::from_raw_fd(master), OwnedFd::from_raw_fd(slave))
        };
        command
            .stdin(Stdio::from(slave.try_clone().unwrap()))
            .stdout(Stdio::from(slave.try_clone().unwrap()))
            .stderr(Stdio::from(slave));
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() == -1 || libc::ioctl(0, libc::TIOCSCTTY, 0) == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let child = command.spawn().expect("spawn nanonet in a terminal");
        drop(command);

        let mut reader = master.try_clone().unwrap();
        let (sender, output) = channel();
        std::thread::spawn(move || {
            let mut buffer = [0; 4096];
            while let Ok(count @ 1..) = reader.read(&mut buffer) {
                if sender.send(buffer[..count].to_vec()).is_err() {
                    break;
                }
            }
        });
        Self {
            child,
            master,
            output,
            pending: String::new(),
        }
    }

    fn send(&mut self, text: &str) {
        self.master.write_all(text.as_bytes()).unwrap();
    }

    /// Wait for `needle` and return everything up to and including it.
    fn expect(&mut self, needle: &str) -> String {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if let Some(index) = self.pending.find(needle) {
                let rest = self.pending.split_off(index + needle.len());
                return std::mem::replace(&mut self.pending, rest);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            match self.output.recv_timeout(left) {
                Ok(data) => self.pending.push_str(&String::from_utf8_lossy(&data)),
                Err(e) => panic!("no {needle:?} ({e}) in: {}", self.pending),
            }
        }
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Skip a test whose requirements are missing, or fail it if
/// `NANONET_TEST_NO_SKIP` is set, as in CI.
fn skip(reason: &str) {
    assert!(
        std::env::var_os("NANONET_TEST_NO_SKIP").is_none(),
        "test cannot run: {reason}"
    );
    eprintln!("skipping: {reason}");
}

#[test]
fn ctrl_c_stops_the_command_but_not_the_shell() {
    let available = Command::new("unshare")
        .args(["-Urmn", "true"])
        .status()
        .is_ok_and(|status| status.success());
    if !available {
        skip("unprivileged user/network namespaces are unavailable");
        return;
    }
    let dir = std::env::temp_dir().join(format!("nanonet-test-ctrl-c-{}", std::process::id()));
    fs::create_dir_all(dir.join("netns")).unwrap();
    fs::create_dir_all(dir.join("run")).unwrap();

    let mut command = Command::new("unshare");
    command
        .arg("-Urmn")
        .arg(env!("CARGO_BIN_EXE_nanonet"))
        .arg("up")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/topologies/basic.yaml"))
        .env("NANONET_NETNS_DIR", dir.join("netns"))
        .env("NANONET_RUN_DIR", dir.join("run"))
        .env("HOME", &dir)
        .env("TERM", "xterm");
    let mut terminal = Terminal::spawn(command);

    // The editor redraws the prompt while typing, so wait for output that only
    // the command itself produces before looking for the next prompt.
    terminal.expect(PROMPT);
    terminal.send("sendCmd h2 sleep 60\r");
    terminal.expect("*** running");
    terminal.expect(PROMPT);

    terminal.send("h1 ping h2\r");
    terminal.expect("icmp_seq=1");
    terminal.send(CTRL_C);
    terminal.expect("ping statistics");
    let after_ping = terminal.expect(PROMPT);
    assert!(!after_ping.contains("tearing down"), "{after_ping}");
    assert!(!after_ping.contains("exit status"), "{after_ping}");

    // The background command survived, and waiting for it can be interrupted.
    terminal.send("wait\r");
    std::thread::sleep(Duration::from_millis(500));
    terminal.send(CTRL_C);
    terminal.expect("h2: still running");
    terminal.expect(PROMPT);

    // Ctrl-C at the prompt keeps the shell open too, and the lab still works.
    terminal.send(CTRL_C);
    terminal.expect(PROMPT);
    terminal.send("pingall\r");
    terminal.expect("3/3 passed");
    terminal.expect(PROMPT);
    terminal.send("exit\r");

    let deadline = Instant::now() + Duration::from_secs(15);
    let status = loop {
        if let Some(status) = terminal.child.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < deadline, "nanonet did not exit");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(status.success(), "{status}");
    assert_eq!(fs::read_dir(dir.join("netns")).unwrap().count(), 0);
    assert_eq!(fs::read_dir(dir.join("run")).unwrap().count(), 0);
    let _ = fs::remove_dir_all(dir);
}
