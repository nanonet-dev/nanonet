use std::fs::File;
use std::net::IpAddr;
use std::os::unix::process::CommandExt;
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

/// Interface counters read from the kernel statistics sysfs files.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct InterfaceCounters {
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    pub rx_packets: u64,
    pub tx_packets: u64,
    pub rx_errors: u64,
    pub tx_errors: u64,
    pub rx_dropped: u64,
    pub tx_dropped: u64,
}

/// Parsed statistics from an ICMP echo measurement.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PingStats {
    pub sent: u32,
    pub received: u32,
    pub loss_percent: f64,
    pub rtt_min_ms: Option<f64>,
    pub rtt_avg_ms: Option<f64>,
    pub rtt_max_ms: Option<f64>,
    pub rtt_mdev_ms: Option<f64>,
}

impl PingStats {
    pub fn success(&self) -> bool {
        self.sent > 0 && self.received == self.sent
    }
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
    forwarding: bool,
    interfaces: Vec<Interface>,
}

impl Host {
    pub fn new(config: &HostConfig) -> Self {
        Self::in_dir(config, &super::namespace::netns_dir())
    }

    /// Create a host whose namespace lives in a specific namespace directory,
    /// such as a lab-scoped directory for concurrent deployments.
    pub fn in_dir(config: &HostConfig, netns_dir: &Path) -> Self {
        Self {
            name: config.name().to_string(),
            namespace: Namespace::at(netns_dir, config.name()),
            ip: config.ip(),
            subnet_mask: config.subnet_mask(),
            ipv6: config.ipv6(),
            subnet_mask6: config.subnet_mask6(),
            gateway: config.gateway(),
            configured_mac: config.mac(),
            forwarding: config.forwarding(),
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

    pub fn forwarding(&self) -> bool {
        self.forwarding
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
        self.configure_with(&netlink)
    }

    /// Bring up the host using an existing netlink handle for its namespace.
    pub fn configure_with(&self, netlink: &Netlink) -> Result<()> {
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
        if self.forwarding {
            let output = self.output_shell(
                "echo 1 > /proc/sys/net/ipv4/ip_forward &&                  (echo 1 > /proc/sys/net/ipv6/conf/all/forwarding 2>/dev/null || true)",
            )?;
            if !output.status.success() {
                return Err(Error::Command(format!(
                    "failed to enable forwarding in host '{}': {}",
                    self.name,
                    String::from_utf8_lossy(&output.stderr)
                )));
            }
        }
        Ok(())
    }

    /// Assign an IPv4/IPv6 address to an additional interface inside the host.
    pub fn add_address_to_interface(
        &self,
        iface: &str,
        address: IpAddr,
        prefix_len: u8,
    ) -> Result<()> {
        let netlink = Netlink::in_namespace(Some(&self.namespace))?;
        let index = netlink.require_link_index(iface)?;
        netlink.add_address(index, address, prefix_len)
    }

    /// Add a static neighbour entry for `target` on this host's first
    /// interface.
    pub fn add_neighbour(&self, target: IpAddr, mac: [u8; 6]) -> Result<()> {
        let netlink = Netlink::in_namespace(Some(&self.namespace))?;
        self.add_neighbour_with(&netlink, target, mac)
    }

    /// Add a static neighbour entry using an existing netlink handle.
    pub fn add_neighbour_with(
        &self,
        netlink: &Netlink,
        target: IpAddr,
        mac: [u8; 6],
    ) -> Result<()> {
        let Some(interface) = self.first_interface() else {
            return Ok(());
        };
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
    /// to `output_path`. Used by the REPL's background command support. The
    /// command gets its own process group, so Ctrl-C does not reach it.
    pub fn spawn_shell_to_file(&self, command: &str, output_path: &Path) -> Result<Child> {
        let file = File::create(output_path)?;
        let stderr = file.try_clone()?;
        let (mut process, _ns_file) = self.command(command)?;
        process.stdin(Stdio::null());
        process.stdout(Stdio::from(file));
        process.stderr(Stdio::from(stderr));
        process.process_group(0);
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

    /// Like [`Host::spawn_program`], but in a new process group so that Ctrl-C
    /// in the calling terminal does not reach the program.
    pub fn spawn_background_program(&self, program: &str, args: &[&str]) -> Result<Child> {
        if program.is_empty() {
            return Err(Error::Command("empty program".into()));
        }
        let mut process = Command::new(program);
        process.args(args).process_group(0);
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

    /// Run `count` ICMP echo requests and parse loss and RTT statistics.
    ///
    /// If this host has no route to `target`, for example because its link is
    /// down, all `count` requests are reported as lost.
    pub fn ping_stats(&self, target: IpAddr, count: u32, timeout_secs: u32) -> Result<PingStats> {
        let interval = if count > 1 {
            format!(" -i {:.3}", (timeout_secs.max(1) as f64) / (count as f64))
        } else {
            String::new()
        };
        let command = match target {
            IpAddr::V4(_) => {
                format!("LC_ALL=C ping -c {count} -W {timeout_secs}{interval} {target}")
            }
            IpAddr::V6(_) => {
                format!("LC_ALL=C ping -6 -c {count} -W {timeout_secs}{interval} {target}")
            }
        };
        let output = self.output_shell(&command)?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let text = format!("{stdout}\n{stderr}");
        parse_ping_stats(&text, count).ok_or_else(|| {
            Error::Command(format!(
                "ping failed before sending packets: {}",
                text.trim()
            ))
        })
    }

    /// Read interface counters from `/proc/net/dev` inside this host's
    /// namespace. `/proc` is namespace-aware, unlike inherited sysfs mounts.
    pub fn interface_counters(&self, iface: &str) -> Result<InterfaceCounters> {
        let output = self.output_shell("cat /proc/net/dev")?;
        if !output.status.success() {
            return Err(Error::Command(format!(
                "cannot read interface counters for '{iface}': {}",
                String::from_utf8_lossy(&output.stderr)
            )));
        }
        let text = String::from_utf8_lossy(&output.stdout);
        parse_proc_net_dev(&text, iface)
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

pub(crate) fn parse_proc_net_dev(text: &str, iface: &str) -> Result<InterfaceCounters> {
    for line in text.lines() {
        let Some((name, data)) = line.split_once(':') else {
            continue;
        };
        if name.trim() != iface {
            continue;
        }
        let values: Vec<u64> = data
            .split_whitespace()
            .filter_map(|token| token.parse::<u64>().ok())
            .collect();
        if values.len() < 12 {
            break;
        }
        // /proc/net/dev: rx_bytes rx_packets rx_errs rx_drop ... (8 columns)
        // then tx_bytes tx_packets tx_errs tx_drop.
        return Ok(InterfaceCounters {
            rx_bytes: values[0],
            tx_bytes: values[8],
            rx_packets: values[1],
            tx_packets: values[9],
            rx_errors: values[2],
            tx_errors: values[10],
            rx_dropped: values[3],
            tx_dropped: values[11],
        });
    }
    Err(Error::Command(format!(
        "interface '{iface}' not found in /proc/net/dev"
    )))
}

/// Parse the output of a ping of `count` requests. Returns `None` if ping
/// failed for a reason that says nothing about the network.
fn parse_ping_stats(text: &str, count: u32) -> Option<PingStats> {
    let mut stats = PingStats {
        sent: count,
        ..PingStats::default()
    };
    let mut parsed_summary = false;
    for line in text.lines() {
        let lowercase = line.to_ascii_lowercase();
        if lowercase.contains("packets transmitted") || lowercase.contains("packets received") {
            let segments: Vec<&str> = lowercase.split(',').collect();
            for segment in &segments {
                let number = segment
                    .split_whitespace()
                    .next()
                    .and_then(|token| token.parse::<u32>().ok());
                if segment.contains("transmitted")
                    && let Some(value) = number
                {
                    stats.sent = value;
                    parsed_summary = true;
                } else if segment.contains("received")
                    && let Some(value) = number
                {
                    stats.received = value;
                } else if segment.contains("loss") {
                    for token in segment.split_whitespace() {
                        if let Some(percent) = token
                            .trim_end_matches("%,")
                            .parse::<f64>()
                            .ok()
                            .filter(|_| token.contains('%'))
                        {
                            stats.loss_percent = percent;
                            break;
                        }
                    }
                }
            }
        }
        if let Some((_, rest)) = lowercase.split_once("min/avg/max")
            && let Some((_, values)) = rest.split_once('=')
        {
            let values = values.split_whitespace().next().unwrap_or("");
            let parts: Vec<Option<f64>> =
                values.split('/').map(|p| p.parse::<f64>().ok()).collect();
            if parts.len() >= 3 {
                stats.rtt_min_ms = parts[0];
                stats.rtt_avg_ms = parts[1];
                stats.rtt_max_ms = parts[2];
                stats.rtt_mdev_ms = parts.get(3).copied().flatten();
            }
        }
    }
    if !parsed_summary {
        // Without a route, ping exits before sending and prints no summary.
        let lowercase = text.to_ascii_lowercase();
        if !lowercase.contains("network is unreachable") && !lowercase.contains("no route to host")
        {
            return None;
        }
        stats.loss_percent = 100.0;
    } else if stats.loss_percent == 0.0 && stats.received < stats.sent {
        stats.loss_percent = if stats.sent == 0 {
            100.0
        } else {
            100.0 * f64::from(stats.sent - stats.received) / f64::from(stats.sent)
        };
    }
    Some(stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_iputils_ping_summary() {
        let text = "3 packets transmitted, 2 received, 33.3333% packet loss, time 2003ms\n\
                    rtt min/avg/max/mdev = 10.123/12.456/14.789/1.111 ms";
        let stats = parse_ping_stats(text, 3).unwrap();
        assert_eq!(stats.sent, 3);
        assert_eq!(stats.received, 2);
        assert!((stats.loss_percent - 33.3333).abs() < 0.01);
        assert_eq!(stats.rtt_min_ms, Some(10.123));
        assert_eq!(stats.rtt_avg_ms, Some(12.456));
    }

    #[test]
    fn parses_busybox_ping_summary() {
        let text = "2 packets transmitted, 2 packets received, 0% packet loss\n\
                    round-trip min/avg/max = 1.0/1.5/2.0 ms";
        let stats = parse_ping_stats(text, 2).unwrap();
        assert!(stats.success());
        assert_eq!(stats.loss_percent, 0.0);
        assert_eq!(stats.rtt_avg_ms, Some(1.5));
    }

    #[test]
    fn ping_without_a_route_is_total_loss() {
        let stats = parse_ping_stats("ping: connect: Network is unreachable", 4).unwrap();
        assert_eq!((stats.sent, stats.received), (4, 0));
        assert_eq!(stats.loss_percent, 100.0);
        assert!(!stats.success());
    }

    #[test]
    fn ping_that_cannot_run_is_not_reported_as_loss() {
        assert!(parse_ping_stats("/bin/sh: 1: ping: not found", 4).is_none());
    }
}
