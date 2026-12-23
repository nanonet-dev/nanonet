use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;

use crate::config::ControllerSpec;
use crate::error::{Error, Result};

/// A controller process spawned by nanonet and torn down with the topology.
pub struct ControllerProcess {
    name: String,
    command: String,
    target: String,
    child: Child,
}

impl ControllerProcess {
    pub fn spawn(spec: &ControllerSpec) -> Result<Option<Self>> {
        let ControllerSpec::Process { command, target } = spec else {
            return Ok(None);
        };
        let child = Command::new("/bin/sh")
            .arg("-c")
            .arg(command)
            .stdin(Stdio::null())
            // Ctrl-C in the interactive shell must not stop the controller.
            .process_group(0)
            .spawn()?;
        let mut process = Self {
            name: "c0".to_string(),
            command: command.clone(),
            target: target.clone(),
            child,
        };
        process.wait_listening()?;
        Ok(Some(process))
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn command(&self) -> &str {
        &self.command
    }

    pub fn target(&self) -> &str {
        &self.target
    }

    fn wait_listening(&mut self) -> Result<()> {
        let Some(address) = parse_tcp_target(&self.target) else {
            return Ok(());
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(status) = self.child.try_wait()? {
                return Err(Error::Command(format!(
                    "controller command '{}' exited early with {status}",
                    self.command
                )));
            }
            if TcpStream::connect_timeout(&address, Duration::from_millis(200)).is_ok() {
                // A probe connection to an OpenFlow controller can cause a
                // harmless handshake error in the controller log.
                return Ok(());
            }
            if Instant::now() >= deadline {
                tracing::warn!(
                    "controller '{}' did not start listening on {} within 5s",
                    self.command,
                    self.target
                );
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    pub fn kill(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            // The child leads its own group; include anything its shell started.
            let _ = killpg(Pid::from_raw(self.child.id() as i32), Signal::SIGKILL);
        }
        let _ = self.child.wait();
    }
}

impl Drop for ControllerProcess {
    fn drop(&mut self) {
        self.kill();
    }
}

fn parse_tcp_target(target: &str) -> Option<SocketAddr> {
    // Only tcp/ptcp targets can be probed with a plain TCP connection.
    let address = target
        .strip_prefix("tcp:")
        .or_else(|| target.strip_prefix("ptcp:"))?;
    let (host, port) = address.rsplit_once(':')?;
    let host = host.trim_matches(['[', ']']);
    let host = if host.is_empty() { "127.0.0.1" } else { host };
    let port: u16 = port.parse().ok()?;
    (host, port)
        .to_socket_addrs()
        .ok()?
        .next()
        .filter(|addr| addr.port() == port)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn parses_tcp_targets() {
        let address = parse_tcp_target("tcp:127.0.0.1:6653").unwrap();
        assert_eq!(address.port(), 6653);
        assert!(parse_tcp_target("unix:/tmp/db.sock").is_none());
        assert!(parse_tcp_target("ssl:127.0.0.1:6653").is_none());
    }

    #[test]
    fn spawned_controller_process_is_killed_on_drop() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let pid_file = std::env::temp_dir().join(format!(
            "nanonet-controller-test-{}-{nanos}.pid",
            std::process::id()
        ));
        let spec = ControllerSpec::Process {
            command: format!("echo $$ > {}; exec sleep 30", pid_file.display()),
            target: "unix:/tmp/nanonet-test-controller".into(),
        };
        let process = ControllerProcess::spawn(&spec).unwrap().unwrap();
        let mut pid = None;
        for _ in 0..100 {
            if let Ok(contents) = fs::read_to_string(&pid_file)
                && let Ok(parsed) = contents.trim().parse::<u32>()
            {
                pid = Some(parsed);
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let pid = pid.expect("controller process wrote its pid");
        assert!(crate::runtime::state::pid_alive(pid));
        drop(process);
        for _ in 0..50 {
            if !crate::runtime::state::pid_alive(pid) {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!crate::runtime::state::pid_alive(pid));
        let _ = fs::remove_file(pid_file);
    }
}
