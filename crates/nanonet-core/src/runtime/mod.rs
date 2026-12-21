use std::collections::{HashMap, HashSet};
use std::os::fd::AsRawFd;

use crate::config::{HostConfig, LinkConfig, LinkParams, SwitchConfig, SwitchType};
use crate::error::{Error, Result};
use crate::topology::Topology;

pub mod exec;
mod host;
mod link;
mod namespace;
mod netlink;
pub mod state;
mod switch;
mod tc;

pub use host::{Host, Interface};
pub use link::{Link, NodeKind};
pub use namespace::Namespace;
pub use netlink::Netlink;
pub use state::State;
pub use switch::LinuxBridge;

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

/// The deployed topology. Dropping the runtime tears down every resource it
/// created; teardown is idempotent so partial deployments are also cleaned up.
pub struct Runtime {
    topology: Topology,
    hosts: Vec<Host>,
    bridges: Vec<LinuxBridge>,
    links: Vec<Link>,
    state_path: Option<std::path::PathBuf>,
    cleaned: bool,
}

struct EndpointSpec<'a> {
    node: &'a str,
    kind: NodeKind,
    iface: &'a str,
    port: u16,
    index: u32,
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
            links: Vec::new(),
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

        // Record intended names before touching the kernel. If the process is
        // killed mid-deployment, `nanonet clean` can still find the resources.
        let provisional = State::new(
            self.topology.name(),
            host_configs.iter().map(|h| h.name().to_string()).collect(),
            switch_configs
                .iter()
                .map(|s| s.name().to_string())
                .collect(),
            Vec::new(),
        );
        match state::save(&provisional) {
            Ok(path) => self.state_path = Some(path),
            Err(e) => tracing::warn!("could not write runtime state: {e}"),
        }

        for config in &host_configs {
            let host = Host::new(config);
            host.create()?;
            self.hosts.push(host);
        }

        for config in &switch_configs {
            match config.switch_type() {
                SwitchType::LinuxBridge => {
                    let mut bridge = LinuxBridge::new(config.name());
                    bridge.create()?;
                    self.bridges.push(bridge);
                }
                SwitchType::OpenvSwitch { .. } => {
                    return Err(Error::Unsupported(format!(
                        "switch '{}' uses Open vSwitch; OVS support is not implemented yet",
                        config.name()
                    )));
                }
            }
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

        let root = Netlink::root()?;

        for config in &link_configs {
            let (kind_a, kind_b) = (
                endpoint_kind(config.node_a(), &host_names, &switch_names)?,
                endpoint_kind(config.node_b(), &host_names, &switch_names)?,
            );

            let port_a = next_port(&mut ports, config.node_a())?;
            let port_b = next_port(&mut ports, config.node_b())?;
            let iface_a = format!("{}-eth{port_a}", config.node_a());
            let iface_b = format!("{}-eth{port_b}", config.node_b());
            link::validate_ifname(&iface_a)?;
            link::validate_ifname(&iface_b)?;

            root.add_veth(&iface_a, &iface_b)?;
            let index_a = root.require_link_index(&iface_a)?;
            let index_b = root.require_link_index(&iface_b)?;

            let endpoint_a = EndpointSpec {
                node: config.node_a(),
                kind: kind_a,
                iface: &iface_a,
                port: port_a,
                index: index_a,
            };
            let endpoint_b = EndpointSpec {
                node: config.node_b(),
                kind: kind_b,
                iface: &iface_b,
                port: port_b,
                index: index_b,
            };
            self.configure_link_endpoint(&endpoint_a, config.params(), &root)?;
            self.configure_link_endpoint(&endpoint_b, config.params(), &root)?;

            self.links.push(Link {
                node_a: config.node_a().to_string(),
                node_b: config.node_b().to_string(),
                iface_a,
                iface_b,
                kind_a,
                kind_b,
                port_a,
                port_b,
                params: config.params().clone(),
            });
        }

        for host in &self.hosts {
            host.configure()?;
        }

        let state = State::new(
            self.topology.name(),
            self.hosts.iter().map(|h| h.name().to_string()).collect(),
            self.bridges.iter().map(|b| b.name().to_string()).collect(),
            self.links.iter().map(Link::describe).collect(),
        );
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
    ) -> Result<()> {
        let mac = link::mac_address(endpoint.node, endpoint.port);
        match endpoint.kind {
            NodeKind::Host => {
                let host = self
                    .hosts
                    .iter_mut()
                    .find(|h| h.name() == endpoint.node)
                    .ok_or_else(|| {
                        Error::Config(format!("host '{}' is not deployed", endpoint.node))
                    })?;
                host.add_interface(endpoint.iface, endpoint.port);

                let ns_file = host.namespace().open()?;
                root.move_to_fd(endpoint.index, ns_file.as_raw_fd())?;
                drop(ns_file);

                let host_netlink = Netlink::in_namespace(Some(host.namespace()))?;
                let index = host_netlink.require_link_index(endpoint.iface)?;
                host_netlink.set_mac(index, mac)?;
                host_netlink.set_up(index, true)?;
                host_netlink.replace_netem(index, params)?;
            }
            NodeKind::Switch => {
                let bridge = self
                    .bridges
                    .iter()
                    .find(|b| b.name() == endpoint.node)
                    .ok_or_else(|| {
                        Error::Config(format!("switch '{}' is not deployed", endpoint.node))
                    })?;
                let bridge_index = bridge.ifindex().ok_or_else(|| {
                    Error::Config(format!("switch '{}' has no ifindex", endpoint.node))
                })?;

                root.set_master(endpoint.index, bridge_index)?;
                root.set_mac(endpoint.index, mac)?;
                root.set_up(endpoint.index, true)?;
                root.replace_netem(endpoint.index, params)?;
            }
        }

        tracing::debug!("linked {}:{}", endpoint.node, endpoint.iface);
        Ok(())
    }

    pub fn topology(&self) -> &Topology {
        &self.topology
    }

    pub fn hosts(&self) -> &[Host] {
        &self.hosts
    }

    pub fn bridges(&self) -> &[LinuxBridge] {
        &self.bridges
    }

    pub fn links(&self) -> &[Link] {
        &self.links
    }

    pub fn host(&self, name: &str) -> Option<&Host> {
        self.hosts.iter().find(|h| h.name() == name)
    }

    pub fn switch(&self, name: &str) -> Option<&LinuxBridge> {
        self.bridges.iter().find(|b| b.name() == name)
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
            .ok_or_else(|| Error::Config(format!("host '{target}' has no IP address")))?;
        source_host.ping(ip, timeout_secs)
    }

    pub fn ping_all(&self, timeout_secs: u32) -> PingSummary {
        let mut summary = PingSummary::default();
        for (i, source) in self.hosts.iter().enumerate() {
            for target in self.hosts.iter().skip(i + 1) {
                summary.total += 1;
                match self.ping_pair(source.name(), target.name(), timeout_secs) {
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

    /// Set all links between two nodes up or down. Returns the number of links
    /// affected.
    pub fn set_link_state(&self, node_a: &str, node_b: &str, up: bool) -> Result<usize> {
        let mut affected = 0;
        let root = Netlink::root()?;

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
                        let netlink = Netlink::in_namespace(Some(host.namespace()))?;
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
    /// nodes. The operation is applied to both link endpoints. Passing empty
    /// parameters removes existing shaping from the link.
    pub fn set_link_params(
        &self,
        node_a: &str,
        node_b: &str,
        params: &LinkParams,
    ) -> Result<usize> {
        crate::topology::validate_link_params(params).map_err(Error::Config)?;

        let root = Netlink::root()?;
        let mut affected = 0;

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
                        let netlink = Netlink::in_namespace(Some(host.namespace()))?;
                        let index = netlink.require_link_index(iface)?;
                        netlink.replace_netem(index, params)?;
                    }
                    NodeKind::Switch => {
                        let index = root.require_link_index(iface)?;
                        root.replace_netem(index, params)?;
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

    /// Tear down all resources. Safe to call more than once.
    pub fn teardown(&mut self) {
        if self.cleaned {
            return;
        }
        self.cleaned = true;

        for host in &self.hosts {
            if let Err(e) = host.delete() {
                tracing::warn!("failed to delete host '{}': {e}", host.name());
            }
        }
        for bridge in &self.bridges {
            if let Err(e) = bridge.delete() {
                tracing::warn!("failed to delete bridge '{}': {e}", bridge.name());
            }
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
