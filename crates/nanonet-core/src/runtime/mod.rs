use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::os::fd::AsRawFd;
use std::path::PathBuf;

use crate::config::{HostConfig, LinkConfig, LinkParams, SwitchConfig, SwitchType};
use crate::error::{Error, Result};
use crate::topology::Topology;

mod cgroup;
mod controller;
pub mod exec;
mod host;
mod hosts;
mod lab;
mod link;
mod namespace;
mod nat;
mod netlink;
pub mod ovs;
pub mod state;
mod switch;
mod tc;

pub use controller::ControllerProcess;
pub use host::{Host, Interface, InterfaceCounters, PingStats};
pub use link::{Link, NodeKind};
pub use namespace::Namespace;
pub use nat::NatGateway;
pub use netlink::{Netlink, NetlinkPool};
pub use state::State;
pub use switch::{Switch, SwitchKind};

use lab::LabScope;

#[derive(Clone, Debug, Default)]
pub struct PingSummary {
    pub passed: usize,
    pub total: usize,
    pub failures: Vec<String>,
}

impl PingSummary {
    pub fn success(&self) -> bool {
        self.failures.is_empty()
    }
}

#[derive(Clone, Debug)]
pub struct IperfResult {
    pub source: String,
    pub target: String,
    pub mbps: Option<f64>,
    pub raw: String,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct LinkEndpointStats {
    pub node: String,
    pub peer: String,
    pub iface: String,
    pub kind: String,
    pub counters: InterfaceCounters,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct TopologyStats {
    pub timestamp_unix: u64,
    pub links: Vec<LinkEndpointStats>,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct ExperimentMetadata {
    pub nanonet_version: String,
    pub kernel_release: String,
    pub timestamp_unix: u64,
    pub pid: u32,
    pub topology: String,
    pub topology_hash: String,
    pub nat: bool,
    pub static_arp: bool,
    pub hosts: usize,
    pub switches: usize,
    pub links: usize,
}

/// The deployed topology. Dropping the runtime tears down every resource it
/// created; teardown is idempotent so partial deployments are also cleaned up.
pub struct Runtime {
    topology: Topology,
    hosts: Vec<Host>,
    bridges: Vec<Switch>,
    controllers: Vec<ControllerProcess>,
    nat: Option<NatGateway>,
    links: Vec<Link>,
    netlinks: NetlinkPool,
    netns_dir: Option<PathBuf>,
    cgroup: Option<PathBuf>,
    state_path: Option<std::path::PathBuf>,
    cleaned: bool,
}

struct EndpointSpec<'a> {
    node: &'a str,
    kind: NodeKind,
    iface: &'a str,
    port: u16,
}

impl Runtime {
    pub fn deploy(topology: Topology) -> Result<Self> {
        if !nix::unistd::geteuid().is_root() {
            return Err(Error::NotRoot);
        }

        let topology = topology.build()?;
        let mut runtime = Self {
            topology,
            hosts: Vec::new(),
            bridges: Vec::new(),
            controllers: Vec::new(),
            nat: None,
            links: Vec::new(),
            netlinks: NetlinkPool::new(),
            netns_dir: None,
            cgroup: None,
            state_path: None,
            cleaned: false,
        };

        if let Err(e) = runtime.deploy_inner() {
            runtime.teardown();
            return Err(e);
        }
        Ok(runtime)
    }

    fn deploy_inner(&mut self) -> Result<()> {
        let host_configs: Vec<HostConfig> = self.topology.hosts().to_vec();
        let switch_configs: Vec<SwitchConfig> = self.topology.switches().to_vec();
        let link_configs: Vec<LinkConfig> = self.topology.links().to_vec();
        let scope = LabScope::new(self.topology.name());
        self.netns_dir = Some(scope.netns_dir().to_path_buf());
        if host_configs.iter().any(|h| h.cpu().is_some()) {
            self.cgroup = Some(cgroup::lab_path(scope.netns_dir()));
        }

        // Record intended names before touching the kernel. If the process is
        // killed mid-deployment, `nanonet clean` can still find the resources.
        let bridge_kernel_names: Vec<String> = switch_configs
            .iter()
            .map(|s| scope.root_name(s.name()))
            .collect();
        let mut provisional = State::new(
            self.topology.name(),
            host_configs.iter().map(|h| h.name().to_string()).collect(),
            bridge_kernel_names.clone(),
            Vec::new(),
        );
        provisional.netns_dir = scope.netns_dir().display().to_string();
        provisional.cgroup = self.cgroup.clone();
        provisional.interface_prefix = Some(scope.prefix().to_string());
        provisional.ovs_bridges = switch_configs
            .iter()
            .filter(|s| matches!(s.switch_type(), SwitchType::OpenvSwitch { .. }))
            .map(|s| scope.root_name(s.name()))
            .collect();
        match state::save(&provisional) {
            Ok(path) => self.state_path = Some(path),
            Err(e) => tracing::warn!("could not write runtime state: {e}"),
        }

        if let Some(controller) = ControllerProcess::spawn(self.topology.controller())? {
            self.controllers.push(controller);
        }

        for config in &host_configs {
            let host = Host::in_dir(config, scope.netns_dir());
            host.create()?;
            self.hosts.push(host);
        }
        hosts::write(scope.netns_dir(), &host_configs)?;
        if let Some(cgroup) = &self.cgroup {
            cgroup::create(cgroup, scope.netns_dir(), &host_configs)?;
        }

        for (config, kernel_name) in switch_configs.iter().zip(bridge_kernel_names.iter()) {
            let target = config
                .controller_target(self.topology.controller())
                .map_err(Error::Config)?;
            let switch_type = match config.switch_type() {
                SwitchType::LinuxBridge => SwitchType::LinuxBridge,
                SwitchType::OpenvSwitch { .. } => SwitchType::OpenvSwitch { controller: target },
            };
            let mut switch = Switch::scoped(config.name(), &switch_type, None, kernel_name)
                .with_dpid(config.dpid());
            switch.create()?;
            self.bridges.push(switch);
        }

        let host_names: HashSet<String> =
            host_configs.iter().map(|h| h.name().to_string()).collect();
        let switch_names: HashSet<String> = switch_configs
            .iter()
            .map(|s| s.name().to_string())
            .collect();

        let mut ports: HashMap<String, u16> = HashMap::new();
        for name in &host_names {
            ports.insert(name.clone(), 0);
        }
        for name in &switch_names {
            ports.insert(name.clone(), 1);
        }

        let root = self.netlinks.root()?;
        let mut next_mac: u64 = 1;
        let mut temp_sequence: u64 = 1;

        for config in &link_configs {
            let (kind_a, kind_b) = (
                endpoint_kind(config.node_a(), &host_names, &switch_names)?,
                endpoint_kind(config.node_b(), &host_names, &switch_names)?,
            );

            let port_a = next_port(&mut ports, config.node_a())?;
            let port_b = next_port(&mut ports, config.node_b())?;
            let friendly_a = format!("{}-eth{port_a}", config.node_a());
            let friendly_b = format!("{}-eth{port_b}", config.node_b());
            link::validate_ifname(&friendly_a)?;
            link::validate_ifname(&friendly_b)?;

            let temp_a = scope.temp_veth_name(temp_sequence);
            temp_sequence += 1;
            let temp_b = scope.temp_veth_name(temp_sequence);
            temp_sequence += 1;
            root.add_veth(&temp_a, &temp_b)?;
            let temp_index_a = root.require_link_index(&temp_a)?;
            let temp_index_b = root.require_link_index(&temp_b)?;

            let iface_a = match kind_a {
                NodeKind::Host => {
                    let host = self
                        .hosts
                        .iter()
                        .find(|h| h.name() == config.node_a())
                        .ok_or_else(|| {
                            Error::Config(format!("host '{}' is not deployed", config.node_a()))
                        })?;
                    let ns_file = host.namespace().open()?;
                    root.move_to_fd(temp_index_a, ns_file.as_raw_fd())?;
                    drop(ns_file);
                    let host_netlink = self.netlinks.in_namespace(host.namespace())?;
                    let moved = host_netlink.require_link_index(&temp_a)?;
                    host_netlink.set_name(moved, &friendly_a)?;
                    friendly_a.clone()
                }
                NodeKind::Switch => {
                    let kernel_name = scope.root_name(&friendly_a);
                    if kernel_name != temp_a {
                        root.set_name(temp_index_a, &kernel_name)?;
                    }
                    kernel_name
                }
            };
            let iface_b = match kind_b {
                NodeKind::Host => {
                    let host = self
                        .hosts
                        .iter()
                        .find(|h| h.name() == config.node_b())
                        .ok_or_else(|| {
                            Error::Config(format!("host '{}' is not deployed", config.node_b()))
                        })?;
                    let ns_file = host.namespace().open()?;
                    root.move_to_fd(temp_index_b, ns_file.as_raw_fd())?;
                    drop(ns_file);
                    let host_netlink = self.netlinks.in_namespace(host.namespace())?;
                    let moved = host_netlink.require_link_index(&temp_b)?;
                    host_netlink.set_name(moved, &friendly_b)?;
                    friendly_b.clone()
                }
                NodeKind::Switch => {
                    let kernel_name = scope.root_name(&friendly_b);
                    if kernel_name != temp_b {
                        root.set_name(temp_index_b, &kernel_name)?;
                    }
                    kernel_name
                }
            };

            let endpoint_a = EndpointSpec {
                node: config.node_a(),
                kind: kind_a,
                iface: &iface_a,
                port: port_a,
            };
            let endpoint_b = EndpointSpec {
                node: config.node_b(),
                kind: kind_b,
                iface: &iface_b,
                port: port_b,
            };
            let params_a = config
                .params_for(config.node_a())
                .cloned()
                .unwrap_or_default();
            let params_b = config
                .params_for(config.node_b())
                .cloned()
                .unwrap_or_default();
            self.configure_link_endpoint(&endpoint_a, &params_a, &root, &mut next_mac)?;
            self.configure_link_endpoint(&endpoint_b, &params_b, &root, &mut next_mac)?;

            let vlan_tag = config.vlan_tag();
            let vlan_trunks = config.vlan_trunks().to_vec();
            if vlan_tag.is_some() || !vlan_trunks.is_empty() {
                let (switch_name, port) = match (kind_a, kind_b) {
                    (NodeKind::Switch, NodeKind::Host) => (config.node_a(), iface_a.as_str()),
                    (NodeKind::Host, NodeKind::Switch) => (config.node_b(), iface_b.as_str()),
                    (NodeKind::Switch, NodeKind::Switch) => {
                        return Err(Error::Config(format!(
                            "link {} <-> {}: VLAN configuration requires a host/switch link",
                            config.node_a(),
                            config.node_b()
                        )));
                    }
                    (NodeKind::Host, NodeKind::Host) => {
                        return Err(Error::Config(format!(
                            "link {} <-> {}: VLAN configuration requires an OVS switch endpoint",
                            config.node_a(),
                            config.node_b()
                        )));
                    }
                };
                let switch = self
                    .bridges
                    .iter()
                    .find(|s| s.name() == switch_name)
                    .ok_or_else(|| {
                        Error::Config(format!("switch '{switch_name}' is not deployed"))
                    })?;
                switch.set_port_vlan(port, vlan_tag, &vlan_trunks)?;
            }

            self.links.push(Link {
                node_a: config.node_a().to_string(),
                node_b: config.node_b().to_string(),
                iface_a,
                iface_b,
                kind_a,
                kind_b,
                port_a,
                port_b,
                params: params_a,
                reverse_params: params_b,
                vlan_tag,
                vlan_trunks,
            });
        }

        // Configure hosts in parallel: each host owns a separate namespace, so
        // thread-local setns calls and netlink sockets are independent.
        let pool = &self.netlinks;
        std::thread::scope(|scope| -> Result<()> {
            let handles: Vec<_> = self
                .hosts
                .iter()
                .map(|host| {
                    scope.spawn(move || -> Result<()> {
                        let netlink = pool.in_namespace(host.namespace())?;
                        host.configure_with(&netlink)
                    })
                })
                .collect();
            for handle in handles {
                match handle.join() {
                    Ok(result) => result?,
                    Err(_) => {
                        return Err(Error::Command("host configuration thread panicked".into()));
                    }
                }
            }
            Ok(())
        })?;
        self.configure_static_arp()?;
        // Held until the state below is saved, so that other NAT labs see it.
        let _nat_lock = match self.topology.nat() {
            true => Some(state::lock()?),
            false => None,
        };
        if self.topology.nat() {
            let nat_host = self
                .host("nat0")
                .ok_or_else(|| Error::Config("NAT gateway host 'nat0' is missing".into()))?;
            let ipbase = self.topology.ipbase();
            let gateway = NatGateway::setup_scoped(
                nat_host,
                IpAddr::V4(ipbase.network()),
                ipbase.prefix_len(),
                Some(&scope),
            )?;
            self.nat = Some(gateway);
        }

        let mut state = State::new(
            self.topology.name(),
            self.hosts.iter().map(|h| h.name().to_string()).collect(),
            self.bridges
                .iter()
                .map(|b| b.kernel_name().to_string())
                .collect(),
            self.links.iter().map(Link::describe).collect(),
        );
        state.netns_dir = scope.netns_dir().display().to_string();
        state.cgroup = self.cgroup.clone();
        state.interface_prefix = Some(scope.prefix().to_string());
        state.ovs_bridges = self
            .bridges
            .iter()
            .filter(|b| b.is_ovs())
            .map(|b| b.kernel_name().to_string())
            .collect();
        if let Some(nat) = &self.nat {
            state.nat_root_iface = Some(nat.root_iface().to_string());
            state.previous_ip_forward = nat.previous_ip_forward().map(str::to_string);
        }
        match state::save(&state) {
            Ok(path) => self.state_path = Some(path),
            Err(e) => tracing::warn!("could not write runtime state: {e}"),
        }

        Ok(())
    }

    fn configure_link_endpoint(
        &mut self,
        endpoint: &EndpointSpec<'_>,
        params: &LinkParams,
        root: &Netlink,
        next_mac: &mut u64,
    ) -> Result<()> {
        let custom_mac = if endpoint.kind == NodeKind::Host && endpoint.port == 0 {
            self.host(endpoint.node).and_then(Host::configured_mac)
        } else {
            None
        };
        let mac = match custom_mac {
            Some(mac) => mac,
            None => match self.topology.mac_policy() {
                crate::config::MacPolicy::Hashed => link::mac_address(endpoint.node, endpoint.port),
                crate::config::MacPolicy::Sequential => {
                    let mac = link::sequential_mac(*next_mac);
                    *next_mac += 1;
                    mac
                }
            },
        };
        match endpoint.kind {
            NodeKind::Host => {
                let host = self
                    .hosts
                    .iter_mut()
                    .find(|h| h.name() == endpoint.node)
                    .ok_or_else(|| {
                        Error::Config(format!("host '{}' is not deployed", endpoint.node))
                    })?;
                host.add_interface(endpoint.iface, endpoint.port, mac);

                let host_netlink = self.netlinks.in_namespace(host.namespace())?;
                let index = host_netlink.require_link_index(endpoint.iface)?;
                host_netlink.set_mac(index, mac)?;
                host_netlink.set_up(index, true)?;
                host_netlink.disable_offloads(endpoint.iface)?;
                host_netlink.replace_shaping(index, params)?;
            }
            NodeKind::Switch => {
                let switch = self
                    .bridges
                    .iter()
                    .find(|s| s.name() == endpoint.node)
                    .ok_or_else(|| {
                        Error::Config(format!("switch '{}' is not deployed", endpoint.node))
                    })?;
                let index = root.require_link_index(endpoint.iface)?;
                switch.attach_port(index, endpoint.iface, endpoint.port, mac, params, root)?;
            }
        }

        tracing::debug!("linked {}:{}", endpoint.node, endpoint.iface);
        Ok(())
    }

    fn configure_static_arp(&self) -> Result<()> {
        if !self.topology.static_arp() {
            return Ok(());
        }
        struct ArpPeer {
            name: String,
            addresses: Vec<IpAddr>,
            mac: [u8; 6],
        }
        let mut peers: Vec<ArpPeer> = Vec::new();
        for host in &self.hosts {
            let Some(mac) = host.mac() else {
                continue;
            };
            let mut addresses = Vec::new();
            if let Some(ip) = host.ip() {
                addresses.push(ip);
            }
            if let Some(ipv6) = host.ipv6() {
                addresses.push(ipv6);
            }
            if !addresses.is_empty() {
                peers.push(ArpPeer {
                    name: host.name().to_string(),
                    addresses,
                    mac,
                });
            }
        }
        for host in &self.hosts {
            let netlink = self.netlinks.in_namespace(host.namespace())?;
            for peer in &peers {
                if peer.name == host.name() {
                    continue;
                }
                for address in &peer.addresses {
                    host.add_neighbour_with(&netlink, *address, peer.mac)?;
                }
            }
        }
        Ok(())
    }

    pub fn topology(&self) -> &Topology {
        &self.topology
    }

    pub fn hosts(&self) -> &[Host] {
        &self.hosts
    }

    pub fn bridges(&self) -> &[Switch] {
        &self.bridges
    }

    pub fn controllers(&self) -> &[ControllerProcess] {
        &self.controllers
    }

    pub fn links(&self) -> &[Link] {
        &self.links
    }

    pub fn nat_gateway(&self) -> Option<&NatGateway> {
        self.nat.as_ref()
    }

    pub fn host(&self, name: &str) -> Option<&Host> {
        self.hosts.iter().find(|h| h.name() == name)
    }

    pub fn switch(&self, name: &str) -> Option<&Switch> {
        self.bridges.iter().find(|b| b.name() == name)
    }

    /// Set (or clear) the controller target for an Open vSwitch bridge.
    pub fn set_switch_controller(&self, switch: &str, target: Option<&str>) -> Result<()> {
        let switch = self
            .switch(switch)
            .ok_or_else(|| Error::Config(format!("unknown switch '{switch}'")))?;
        switch.set_controller(target)
    }

    /// Wait until every switch with a controller is connected to it. Returns
    /// the names of the switches that are not connected after `timeout`.
    ///
    /// OVS refreshes the status it reports about every 5 seconds, so allow for
    /// more than that. Passive targets such as `ptcp:` are not waited for.
    pub fn wait_for_controllers(&self, timeout: std::time::Duration) -> Result<Vec<String>> {
        let deadline = std::time::Instant::now() + timeout;
        let mut waiting: Vec<&Switch> = self
            .bridges
            .iter()
            .filter(|s| {
                s.controller()
                    .is_some_and(|target| !target.starts_with('p'))
            })
            .collect();
        while !waiting.is_empty() {
            let connected = ovs::connected_bridges()?;
            waiting.retain(|switch| !connected.contains(switch.kernel_name()));
            if waiting.is_empty() || std::time::Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        Ok(waiting.iter().map(|s| s.name().to_string()).collect())
    }

    pub fn ping_pair(&self, source: &str, target: &str, timeout_secs: u32) -> Result<bool> {
        if source == target {
            return Ok(true);
        }
        let source_host = self
            .host(source)
            .ok_or_else(|| Error::Config(format!("unknown host '{source}'")))?;
        let target_host = self
            .host(target)
            .ok_or_else(|| Error::Config(format!("unknown host '{target}'")))?;
        let ip = target_host
            .ip()
            .or_else(|| target_host.ipv6())
            .ok_or_else(|| Error::Config(format!("host '{target}' has no IP address")))?;
        source_host.ping(ip, timeout_secs)
    }

    /// Measure ICMP loss and latency between two hosts.
    pub fn ping_stats(
        &self,
        source: &str,
        target: &str,
        count: u32,
        timeout_secs: u32,
    ) -> Result<PingStats> {
        if source == target {
            return Ok(PingStats {
                sent: count,
                received: count,
                loss_percent: 0.0,
                rtt_min_ms: Some(0.0),
                rtt_avg_ms: Some(0.0),
                rtt_max_ms: Some(0.0),
                rtt_mdev_ms: Some(0.0),
            });
        }
        let source_host = self
            .host(source)
            .ok_or_else(|| Error::Config(format!("unknown host '{source}'")))?;
        let target_host = self
            .host(target)
            .ok_or_else(|| Error::Config(format!("unknown host '{target}'")))?;
        let ip = target_host
            .ip()
            .or_else(|| target_host.ipv6())
            .ok_or_else(|| Error::Config(format!("host '{target}' has no IP address")))?;
        source_host.ping_stats(ip, count.max(1), timeout_secs.max(1))
    }

    pub fn ping_all(&self, timeout_secs: u32) -> PingSummary {
        self.ping_all_until(timeout_secs, || false)
    }

    /// Like [`Runtime::ping_all`], but give up once `stop` returns true. The
    /// summary then only covers the pairs tested so far.
    pub fn ping_all_until(&self, timeout_secs: u32, stop: impl Fn() -> bool) -> PingSummary {
        let mut summary = PingSummary::default();
        for (i, source) in self.hosts.iter().enumerate() {
            for target in self.hosts.iter().skip(i + 1) {
                let result = self.ping_pair(source.name(), target.name(), timeout_secs);
                if stop() {
                    return summary;
                }
                summary.total += 1;
                match result {
                    Ok(true) => summary.passed += 1,
                    Ok(false) => {
                        summary
                            .failures
                            .push(format!("{} -> {}", source.name(), target.name()))
                    }
                    Err(e) => summary.failures.push(format!(
                        "{} -> {} ({e})",
                        source.name(),
                        target.name()
                    )),
                }
            }
        }
        summary
    }

    /// Run an iperf TCP throughput test between two hosts using the system
    /// `iperf` binary inside their namespaces.
    pub fn iperf_pair(&self, source: &str, target: &str, seconds: u32) -> Result<IperfResult> {
        self.iperf_pair_with_mode(source, target, seconds, false)
    }

    /// Run an iperf UDP throughput test between two hosts.
    pub fn iperf_udp_pair(&self, source: &str, target: &str, seconds: u32) -> Result<IperfResult> {
        self.iperf_pair_with_mode(source, target, seconds, true)
    }

    fn iperf_pair_with_mode(
        &self,
        source: &str,
        target: &str,
        seconds: u32,
        udp: bool,
    ) -> Result<IperfResult> {
        let source_host = self
            .host(source)
            .ok_or_else(|| Error::Config(format!("unknown host '{source}'")))?;
        let target_host = self
            .host(target)
            .ok_or_else(|| Error::Config(format!("unknown host '{target}'")))?;
        let ip = target_host
            .ip()
            .or_else(|| target_host.ipv6())
            .ok_or_else(|| Error::Config(format!("host '{target}' has no IP address")))?;
        let seconds = seconds.clamp(1, 120);
        let port = 5001u16;
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let output_path = std::env::temp_dir().join(format!(
            "nanonet-iperf-{}-{}-{nanos}.out",
            std::process::id(),
            target
        ));
        let has_iperf = target_host
            .output_shell("command -v iperf >/dev/null 2>&1")?
            .status
            .success();
        let has_iperf3 = !has_iperf
            && target_host
                .output_shell("command -v iperf3 >/dev/null 2>&1")?
                .status
                .success();
        if !has_iperf && !has_iperf3 {
            return Err(Error::Command(
                "iperf or iperf3 is required for throughput tests".into(),
            ));
        }
        let mode = if udp { "-u " } else { "" };
        let server_command = if has_iperf {
            format!("iperf -s {mode}-p {port}")
        } else {
            format!("iperf3 -s -p {port}")
        };
        let mut server = target_host.spawn_shell_to_file(&server_command, &output_path)?;
        std::thread::sleep(std::time::Duration::from_millis(300));
        let client_command = if has_iperf {
            if udp {
                format!("iperf -u -c {ip} -p {port} -t {seconds}")
            } else {
                format!("iperf -c {ip} -p {port} -t {seconds}")
            }
        } else if udp {
            format!("iperf3 -u -c {ip} -p {port} -t {seconds}")
        } else {
            format!("iperf3 -c {ip} -p {port} -t {seconds}")
        };
        let output = source_host.output_shell(&client_command);
        let _ = server.kill();
        let _ = server.wait();
        let raw_server = std::fs::read_to_string(&output_path).unwrap_or_default();
        let _ = std::fs::remove_file(&output_path);
        let output = output?;
        let raw_client = String::from_utf8_lossy(&output.stdout).to_string();
        if !output.status.success() {
            return Err(Error::Command(format!(
                "iperf failed: {}{}",
                raw_client,
                String::from_utf8_lossy(&output.stderr)
            )));
        }
        let mbps = parse_iperf_mbps(&raw_client).or_else(|| parse_iperf_mbps(&raw_server));
        Ok(IperfResult {
            source: source.to_string(),
            target: target.to_string(),
            mbps,
            raw: raw_client,
        })
    }

    /// Set all links between two nodes up or down. Returns the number of links
    /// affected.
    pub fn set_link_state(&self, node_a: &str, node_b: &str, up: bool) -> Result<usize> {
        let mut affected = 0;
        let root = self.netlinks.root()?;

        for link in &self.links {
            let matches = (link.node_a == node_a && link.node_b == node_b)
                || (link.node_a == node_b && link.node_b == node_a);
            if !matches {
                continue;
            }
            for (node, iface, kind) in [
                (&link.node_a, &link.iface_a, link.kind_a),
                (&link.node_b, &link.iface_b, link.kind_b),
            ] {
                match kind {
                    NodeKind::Host => {
                        let host = self.host(node).ok_or_else(|| {
                            Error::Config(format!("host '{node}' is not deployed"))
                        })?;
                        let netlink = self.netlinks.in_namespace(host.namespace())?;
                        let index = netlink.require_link_index(iface)?;
                        netlink.set_up(index, up)?;
                    }
                    NodeKind::Switch => {
                        let index = root.require_link_index(iface)?;
                        root.set_up(index, up)?;
                    }
                }
            }
            affected += 1;
        }

        if affected == 0 {
            return Err(Error::Config(format!(
                "no link between '{node_a}' and '{node_b}'"
            )));
        }
        Ok(affected)
    }

    /// Replace the traffic-control parameters on every link between two
    /// nodes with symmetric shaping. Passing empty parameters removes existing
    /// shaping from the link.
    pub fn set_link_params(
        &self,
        node_a: &str,
        node_b: &str,
        params: &LinkParams,
    ) -> Result<usize> {
        self.set_link_params_directional(node_a, node_b, params, params)
    }

    /// Replace the traffic-control parameters on every link between two nodes
    /// with separate per-direction shaping.
    ///
    /// `a_to_b` shapes traffic leaving `node_a`; `b_to_a` shapes traffic
    /// leaving `node_b`, independent of the stored link orientation.
    pub fn set_link_params_directional(
        &self,
        node_a: &str,
        node_b: &str,
        a_to_b: &LinkParams,
        b_to_a: &LinkParams,
    ) -> Result<usize> {
        crate::topology::validate_link_params(a_to_b).map_err(Error::Config)?;
        crate::topology::validate_link_params(b_to_a).map_err(Error::Config)?;

        let root = self.netlinks.root()?;
        let mut affected = 0;

        for link in &self.links {
            let forward = link.node_a == node_a && link.node_b == node_b;
            let reversed = link.node_a == node_b && link.node_b == node_a;
            if !forward && !reversed {
                continue;
            }
            let (params_a, params_b) = if forward {
                (a_to_b, b_to_a)
            } else {
                (b_to_a, a_to_b)
            };
            for (node, iface, kind, params) in [
                (&link.node_a, &link.iface_a, link.kind_a, params_a),
                (&link.node_b, &link.iface_b, link.kind_b, params_b),
            ] {
                match kind {
                    NodeKind::Host => {
                        let host = self.host(node).ok_or_else(|| {
                            Error::Config(format!("host '{node}' is not deployed"))
                        })?;
                        let netlink = self.netlinks.in_namespace(host.namespace())?;
                        let index = netlink.require_link_index(iface)?;
                        netlink.replace_shaping(index, params)?;
                    }
                    NodeKind::Switch => {
                        let index = root.require_link_index(iface)?;
                        root.replace_shaping(index, params)?;
                    }
                }
            }
            affected += 1;
        }

        if affected == 0 {
            return Err(Error::Config(format!(
                "no link between '{node_a}' and '{node_b}'"
            )));
        }
        Ok(affected)
    }

    /// Reproducibility metadata for this deployment.
    pub fn metadata(&self) -> ExperimentMetadata {
        ExperimentMetadata {
            nanonet_version: env!("CARGO_PKG_VERSION").to_string(),
            kernel_release: std::fs::read_to_string("/proc/sys/kernel/osrelease")
                .map(|value| value.trim().to_string())
                .unwrap_or_else(|_| "unknown".to_string()),
            timestamp_unix: unix_timestamp(),
            pid: std::process::id(),
            topology: self.topology.name().to_string(),
            topology_hash: topology_hash(&self.topology),
            nat: self.topology.nat(),
            static_arp: self.topology.static_arp(),
            hosts: self.hosts.len(),
            switches: self.bridges.len(),
            links: self.links.len(),
        }
    }

    /// Collect interface counters for every link endpoint.
    pub fn stats(&self) -> Result<TopologyStats> {
        let mut links = Vec::new();
        for link in &self.links {
            for (node, peer, iface, kind) in [
                (&link.node_a, &link.node_b, &link.iface_a, link.kind_a),
                (&link.node_b, &link.node_a, &link.iface_b, link.kind_b),
            ] {
                let counters = match kind {
                    NodeKind::Host => {
                        let host = self.host(node).ok_or_else(|| {
                            Error::Config(format!("host '{node}' is not deployed"))
                        })?;
                        host.interface_counters(iface)?
                    }
                    NodeKind::Switch => read_root_counters(iface)?,
                };
                links.push(LinkEndpointStats {
                    node: node.clone(),
                    peer: peer.clone(),
                    iface: iface.clone(),
                    kind: match kind {
                        NodeKind::Host => "host".to_string(),
                        NodeKind::Switch => "switch".to_string(),
                    },
                    counters,
                });
            }
        }
        Ok(TopologyStats {
            timestamp_unix: unix_timestamp(),
            links,
        })
    }

    /// Write a reproducible experiment artifact directory containing metadata,
    /// topology description, interface statistics and per-host diagnostics.
    pub fn collect_artifacts(&self, dir: &std::path::Path) -> Result<PathBuf> {
        std::fs::create_dir_all(dir)?;
        let metadata = self.metadata();
        write_json(&dir.join("metadata.json"), &metadata)?;

        let topology_json = serde_json::json!({
            "name": self.topology.name(),
            "ipbase": self.topology.ipbase().to_string(),
            "ipbase6": self.topology.ipbase6().map(|net| net.to_string()),
            "arp": self.topology.static_arp(),
            "nat": self.topology.nat(),
            "controller": format!("{:?}", self.topology.controller()),
            "hosts": self.topology.hosts().iter().map(|host| serde_json::json!({
                "name": host.name(),
                "ip": host.ip().map(|ip| ip.to_string()),
                "subnet_mask": host.subnet_mask(),
                "ipv6": host.ipv6().map(|ip| ip.to_string()),
                "gateway": host.gateway().map(|ip| ip.to_string()),
            })).collect::<Vec<_>>(),
            "switches": self.bridges.iter().map(|switch| serde_json::json!({
                "name": switch.name(),
                "kernel_name": switch.kernel_name(),
                "kind": format!("{:?}", switch.kind()),
            })).collect::<Vec<_>>(),
            "links": self.links.iter().map(|link| serde_json::json!({
                "node_a": link.node_a,
                "node_b": link.node_b,
                "iface_a": link.iface_a,
                "iface_b": link.iface_b,
                "a_to_b": format!("{:?}", link.params),
                "b_to_a": format!("{:?}", link.reverse_params),
                "vlan_tag": link.vlan_tag,
                "vlan_trunks": link.vlan_trunks,
            })).collect::<Vec<_>>(),
        });
        write_json(&dir.join("topology.json"), &topology_json)?;

        let stats = self.stats()?;
        write_json(&dir.join("stats.json"), &stats)?;

        let mut links_text = String::new();
        for link in &self.links {
            links_text.push_str(&format!(
                "{}:{} <-> {}:{}  a_to_b={:?} b_to_a={:?}\n",
                link.node_a,
                link.iface_a,
                link.node_b,
                link.iface_b,
                link.params,
                link.reverse_params
            ));
        }
        std::fs::write(dir.join("links.txt"), links_text)?;

        let hosts_dir = dir.join("hosts");
        std::fs::create_dir_all(&hosts_dir)?;
        for host in &self.hosts {
            let output =
                host.output_shell("ip addr; echo; ip route; echo; ip neigh; echo; ip -s link");
            let text = match output {
                Ok(output) => format!(
                    "stdout:\n{}\nstderr:\n{}",
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                ),
                Err(error) => format!("failed to collect host diagnostics: {error}"),
            };
            std::fs::write(hosts_dir.join(format!("{}-net.txt", host.name())), text)?;
        }
        Ok(dir.to_path_buf())
    }

    /// Tear down all resources. Safe to call more than once.
    pub fn teardown(&mut self) {
        if self.cleaned {
            return;
        }
        self.cleaned = true;

        // Delete root-namespace link ends explicitly before tearing down the
        // bridges they are attached to. Destroying a veth end also destroys
        // its peer, which avoids briefly leaving stale interfaces behind.
        if let Ok(root) = self.netlinks.root() {
            for link in &self.links {
                if link.kind_a == NodeKind::Switch
                    && let Err(e) = root.delete_link_by_name(&link.iface_a)
                {
                    tracing::debug!("failed to delete link '{}': {e}", link.iface_a);
                }
                if link.kind_b == NodeKind::Switch
                    && let Err(e) = root.delete_link_by_name(&link.iface_b)
                {
                    tracing::debug!("failed to delete link '{}': {e}", link.iface_b);
                }
            }
        }

        if let Some(mut gateway) = self.nat.take() {
            gateway.cleanup();
        }
        for host in &self.hosts {
            if let Err(e) = host.delete() {
                tracing::warn!("failed to delete host '{}': {e}", host.name());
            }
        }
        if let Some(path) = self.cgroup.take()
            && let Err(e) = cgroup::remove(&path)
        {
            tracing::warn!("failed to remove host cgroups: {e}");
        }
        for bridge in &self.bridges {
            if let Err(e) = bridge.delete() {
                tracing::warn!("failed to delete bridge '{}': {e}", bridge.name());
            }
        }
        for controller in &mut self.controllers {
            controller.kill();
        }
        self.controllers.clear();
        if let Some(path) = self.netns_dir.take() {
            lab::remove_netns_dir(&path);
        }
        if let Some(path) = self.state_path.take()
            && let Err(e) = state::remove(&path)
        {
            tracing::warn!("failed to remove state file {}: {e}", path.display());
        }
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        self.teardown();
    }
}

fn unix_timestamp() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

/// Hash that is the same for every deployment of the same topology.
fn topology_hash(topology: &Topology) -> String {
    format!("{:016x}", fnv1a64(format!("{topology:?}").as_bytes()))
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = 14_695_981_039_346_656_037u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(1_099_511_628_211);
    }
    hash
}

fn write_json(path: &std::path::Path, value: &impl serde::Serialize) -> Result<()> {
    let data = serde_json::to_vec_pretty(value).map_err(|error| {
        Error::Config(format!("failed to serialize {}: {error}", path.display()))
    })?;
    std::fs::write(path, data)?;
    Ok(())
}

fn read_root_counters(iface: &str) -> Result<InterfaceCounters> {
    let text = std::fs::read_to_string("/proc/net/dev")?;
    host::parse_proc_net_dev(&text, iface)
}

fn endpoint_kind(
    node: &str,
    hosts: &HashSet<String>,
    switches: &HashSet<String>,
) -> Result<NodeKind> {
    if hosts.contains(node) {
        Ok(NodeKind::Host)
    } else if switches.contains(node) {
        Ok(NodeKind::Switch)
    } else {
        Err(Error::Config(format!(
            "link references unknown node '{node}'"
        )))
    }
}

fn next_port(ports: &mut HashMap<String, u16>, node: &str) -> Result<u16> {
    let port = ports
        .get_mut(node)
        .ok_or_else(|| Error::Config(format!("unknown node '{node}'")))?;
    let current = *port;
    *port = port
        .checked_add(1)
        .ok_or_else(|| Error::Config(format!("too many interfaces on '{node}'")))?;
    Ok(current)
}

fn parse_iperf_mbps(output: &str) -> Option<f64> {
    let mut value = None;
    for line in output.lines() {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        for (index, token) in tokens.iter().enumerate() {
            let unit = token.trim_end_matches(',');
            let factor = match unit {
                "Gbits/sec" => 1000.0,
                "Mbits/sec" => 1.0,
                "Kbits/sec" => 0.001,
                "bits/sec" => 0.000_001,
                _ => continue,
            };
            if index > 0
                && let Ok(parsed) = tokens[index - 1].trim_end_matches(',').parse::<f64>()
            {
                value = Some(parsed * factor);
            }
        }
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topology_hash_depends_only_on_the_topology() {
        let hash = |hosts: usize| {
            let mut topology = Topology::new().add_switch("s1", SwitchType::LinuxBridge);
            for host in 1..=hosts {
                let name = format!("h{host}");
                topology = topology.add_host_auto(&name, 24).connect(&name, "s1");
            }
            topology_hash(&topology.build().unwrap())
        };
        assert_eq!(hash(8), hash(8));
        assert_ne!(hash(8), hash(9));
    }
}
