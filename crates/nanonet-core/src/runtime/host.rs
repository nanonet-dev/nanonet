use std::fs::File;
use std::net::IpAddr;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::time::{Duration, Instant};

use crate::config::HostConfig;
use crate::error::{Error, Result};

use super::exec::attach_namespace;
use super::namespace::Namespace;
use super::netlink::Netlink;

#[derive(Clone, Debug)]
pub struct Interface {
    pub name: String,
    pub port: u16,
    pub mac: [u8; 6],
}

/// A host is a persistent network namespace with an isolated loopback and one
/// or more veth interfaces.
pub struct Host {
    name: String,
    namespace: Namespace,
    ip: Option<IpAddr>,
    subnet_mask: u8,
    ipv6: Option<IpAddr>,
    subnet_mask6: u8,
    gateway: Option<IpAddr>,
    configured_mac: Option<[u8; 6]>,
    interfaces: Vec<Interface>,
}

impl Host {
    pub fn new(config: &HostConfig) -> Self {
        Self {
            name: config.name().to_string(),
            namespace: Namespace::new(config.name()),
            ip: config.ip(),
            subnet_mask: config.subnet_mask(),
            ipv6: config.ipv6(),
            subnet_mask6: config.subnet_mask6(),
            gateway: config.gateway(),
            configured_mac: config.mac(),
            interfaces: Vec::new(),
        }
    }

    pub fn create(&self) -> Result<()> {
        self.namespace.create()
    }

    pub fn delete(&self) -> Result<()> {
        self.namespace.delete()
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn namespace(&self) -> &Namespace {
        &self.namespace
    }

    pub fn ip(&self) -> Option<IpAddr> {
        self.ip
    }

    pub fn subnet_mask(&self) -> u8 {
        self.subnet_mask
    }

    pub fn ipv6(&self) -> Option<IpAddr> {
        self.ipv6
    }

    pub fn subnet_mask6(&self) -> u8 {
        self.subnet_mask6
    }

    pub fn gateway(&self) -> Option<IpAddr> {
        self.gateway
    }

    pub fn configured_mac(&self) -> Option<[u8; 6]> {
        self.configured_mac
    }

    pub fn interfaces(&self) -> &[Interface] {
        &self.interfaces
    }

    pub fn add_interface(&mut self, name: &str, port: u16, mac: [u8; 6]) {
        self.interfaces.push(Interface {
            name: name.to_string(),
            port,
            mac,
        });
        self.interfaces.sort_by_key(|i| i.port);
    }

    pub fn first_interface(&self) -> Option<&Interface> {
        self.interfaces.first()
    }

    /// MAC address of the host's first interface, if it has one.
    pub fn mac(&self) -> Option<[u8; 6]> {
        self.first_interface().map(|interface| interface.mac)
    }

    /// Bring up loopback and assign the host addresses and routes to its first
    /// interface.
    ///
    /// A host with no links has no data interface; its configured addresses are
    /// intentionally left unassigned rather than placed on loopback, which
    /// would make them look reachable from inside the host itself.
    pub fn configure(&self) -> Result<()> {
        let netlink = Netlink::in_namespace(Some(&self.namespace))?;
        let lo = netlink.require_link_index("lo")?;
        netlink.set_up(lo, true)?;

        if let Some(interface) = self.first_interface() {
            let target = netlink.require_link_index(&interface.name)?;
            if let Some(ip) = self.ip {
                netlink.add_address(target, ip, self.subnet_mask)?;
            }
            if let Some(ipv6) = self.ipv6 {
                netlink.add_address(target, ipv6, self.subnet_mask6)?;
            }
            if let Some(gateway) = self.gateway {
                netlink.add_default_route(gateway)?;
            }
        }
        Ok(())
    }

    /// Add a static neighbour entry for `target` on this host's first
    /// interface.
    pub fn add_neighbour(&self, target: IpAddr, mac: [u8; 6]) -> Result<()> {
        let Some(interface) = self.first_interface() else {
            return Ok(());
        };
        let netlink = Netlink::in_namespace(Some(&self.namespace))?;
        let target_index = netlink.require_link_index(&interface.name)?;
        let family_v4 = match (target, self.ip) {
            (IpAddr::V4(_), _) => true,
            (IpAddr::V6(_), _) => false,
        };
        if family_v4 && self.ip.is_none() {
            return Ok(());
        }
        if !family_v4 && self.ipv6.is_none() {
            return Ok(());
        }
        netlink.add_neighbour(target_index, target, mac)
    }

    /// Run a shell command in this host's namespace, inheriting stdio.
    pub fn run_shell(&self, command: &str) -> Result<ExitStatus> {
        let (mut process, _ns_file) = self.command(command)?;
        Ok(process.status()?)
    }

    /// Spawn a shell command in this host's namespace without waiting.
    pub fn spawn_shell(&self, command: &str) -> Result<Child> {
        let (mut process, _ns_file) = self.command(command)?;
        Ok(process.spawn()?)
    }

    /// Spawn a shell command in this host's namespace and mirror stdout/stderr
    /// to `output_path`. Used by the REPL's background command support.
    pub fn spawn_shell_to_file(&self, command: &str, output_path: &Path) -> Result<Child> {
        let file = File::create(output_path)?;
        let stderr = file.try_clone()?;
        let (mut process, _ns_file) = self.command(command)?;
        process.stdin(Stdio::null());
        process.stdout(Stdio::from(file));
        process.stderr(Stdio::from(stderr));
        Ok(process.spawn()?)
    }

    /// Spawn an argv-style program in this host's namespace without waiting.
    pub fn spawn_program(&self, program: &str, args: &[&str]) -> Result<Child> {
        if program.is_empty() {
            return Err(Error::Command("empty program".into()));
        }
        let mut process = Command::new(program);
        process.args(args);
        let _ns_file = attach_namespace(&mut process, &self.namespace)?;
        Ok(process.spawn()?)
    }

    /// Run an argv-style program in this host's namespace and wait for it.
    pub fn run_program(&self, program: &str, args: &[&str]) -> Result<ExitStatus> {
        let mut process = Command::new(program);
        process.args(args);
        let _ns_file = attach_namespace(&mut process, &self.namespace)?;
        Ok(process.status()?)
    }

    /// Poll until a TCP port on this host starts accepting connections.
    ///
    /// Returns `Ok(true)` when the port is listening and `Ok(false)` on
    /// timeout or when no TCP probe helper (`bash`) is available.
    pub fn wait_listening(&self, port: u16, timeout: Duration) -> Result<bool> {
        let deadline = Instant::now() + timeout;
        let own_ip = self
            .ip()
            .filter(IpAddr::is_ipv4)
            .map(|ip| ip.to_string())
            .unwrap_or_else(|| "127.0.0.1".to_string());
        let loopback = "127.0.0.1".to_string();
        loop {
            for target in [&loopback, &own_ip] {
                let command = format!("bash -c 'exec 3<>/dev/tcp/{target}/{port}' >/dev/null 2>&1");
                if let Ok(output) = self.output_shell(&command)
                    && output.status.success()
                {
                    return Ok(true);
                }
            }
            if Instant::now() >= deadline {
                return Ok(false);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Run a shell command in this host's namespace and capture its output.
    pub fn output_shell(&self, command: &str) -> Result<Output> {
        let (mut process, _ns_file) = self.command(command)?;
        Ok(process.output()?)
    }

    pub fn ping(&self, target: IpAddr, timeout_secs: u32) -> Result<bool> {
        let command = match target {
            IpAddr::V4(_) => format!("ping -c 1 -W {timeout_secs} {target}"),
            IpAddr::V6(_) => format!("ping -6 -c 1 -W {timeout_secs} {target}"),
        };
        let output = self.output_shell(&command)?;
        Ok(output.status.success())
    }

    fn command(&self, command: &str) -> Result<(Command, std::fs::File)> {
        if command.trim().is_empty() {
            return Err(Error::Command("empty command".into()));
        }
        let mut process = Command::new("/bin/sh");
        process.arg("-c").arg(command);
        let ns_file = attach_namespace(&mut process, &self.namespace)?;
        Ok((process, ns_file))
    }
}
