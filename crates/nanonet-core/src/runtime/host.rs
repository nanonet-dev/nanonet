use std::net::IpAddr;
use std::process::{Command, ExitStatus, Output};

use crate::config::HostConfig;
use crate::error::{Error, Result};

use super::exec::attach_namespace;
use super::namespace::Namespace;
use super::netlink::Netlink;

#[derive(Clone, Debug)]
pub struct Interface {
    pub name: String,
    pub port: u16,
}

/// A host is a persistent network namespace with an isolated loopback and one
/// or more veth interfaces.
pub struct Host {
    name: String,
    namespace: Namespace,
    ip: Option<IpAddr>,
    subnet_mask: u8,
    interfaces: Vec<Interface>,
}

impl Host {
    pub fn new(config: &HostConfig) -> Self {
        Self {
            name: config.name().to_string(),
            namespace: Namespace::new(config.name()),
            ip: config.ip(),
            subnet_mask: config.subnet_mask(),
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

    pub fn interfaces(&self) -> &[Interface] {
        &self.interfaces
    }

    pub fn add_interface(&mut self, name: &str, port: u16) {
        self.interfaces.push(Interface {
            name: name.to_string(),
            port,
        });
        self.interfaces.sort_by_key(|i| i.port);
    }

    pub fn first_interface(&self) -> Option<&Interface> {
        self.interfaces.first()
    }

    /// Bring up loopback and assign the host address to its first interface.
    ///
    /// A host with no links has no data interface; its configured address is
    /// intentionally left unassigned rather than placed on loopback, which
    /// would make it look reachable from inside the host itself.
    pub fn configure(&self) -> Result<()> {
        let netlink = Netlink::in_namespace(Some(&self.namespace))?;
        let lo = netlink.require_link_index("lo")?;
        netlink.set_up(lo, true)?;

        if let Some(ip) = self.ip
            && let Some(interface) = self.first_interface()
        {
            let target = netlink.require_link_index(&interface.name)?;
            netlink.add_address(target, ip, self.subnet_mask)?;
        }
        Ok(())
    }

    /// Run a shell command in this host's namespace, inheriting stdio.
    pub fn run_shell(&self, command: &str) -> Result<ExitStatus> {
        let (mut process, _ns_file) = self.command(command)?;
        Ok(process.status()?)
    }

    /// Run a shell command in this host's namespace and capture its output.
    pub fn output_shell(&self, command: &str) -> Result<Output> {
        let (mut process, _ns_file) = self.command(command)?;
        Ok(process.output()?)
    }

    pub fn ping(&self, target: IpAddr, timeout_secs: u32) -> Result<bool> {
        let command = format!("ping -c 1 -W {timeout_secs} {target}");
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
