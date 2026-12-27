use std::collections::{BTreeSet, HashSet};
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::Path;
use std::time::Duration;

use ipnet::{Ipv4Net, Ipv6Net};
use serde::Deserialize;

use crate::config::{
    ControllerSpec, HostConfig, LinkConfig, LinkParams, MacPolicy, SwitchConfig, SwitchType,
};
use crate::error::{Error, Result};

pub mod templates;

/// Smallest quota the kernel accepts for the 100 ms period in use.
const MIN_HOST_CPU: f64 = 0.01;
const MAX_HOST_CPU: f64 = 4096.0;

/// A declarative network topology.
///
/// The builder is intentionally infallible so it remains pleasant to chain.
/// Errors are accumulated and reported by [`Topology::build`].
#[derive(Clone, Debug)]
pub struct Topology {
    name: String,
    hosts: Vec<HostConfig>,
    switches: Vec<SwitchConfig>,
    links: Vec<LinkConfig>,
    /// Ordered, because the topology hash covers it.
    node_names: BTreeSet<String>,
    ipbase: Ipv4Net,
    ipbase6: Option<Ipv6Net>,
    mac_policy: MacPolicy,
    static_arp: bool,
    controller: ControllerSpec,
    nat: bool,
    nat_ip: Option<IpAddr>,
    errors: Vec<String>,
}

impl Default for Topology {
    fn default() -> Self {
        Self::new()
    }
}

impl Topology {
    pub fn new() -> Self {
        Self {
            name: "topology".to_string(),
            hosts: Vec::new(),
            switches: Vec::new(),
            links: Vec::new(),
            node_names: BTreeSet::new(),
            ipbase: "10.0.0.0/8".parse().expect("default ipbase is valid"),
            ipbase6: None,
            mac_policy: MacPolicy::Hashed,
            static_arp: false,
            controller: ControllerSpec::Standalone,
            nat: false,
            nat_ip: None,
            errors: Vec::new(),
        }
    }

    pub fn with_name(mut self, name: &str) -> Self {
        self.name = name.to_string();
        self
    }

    /// Set the IPv4 range used for hosts that do not have an explicit address.
    pub fn with_ipbase(mut self, cidr: &str) -> Self {
        match cidr.parse::<Ipv4Net>() {
            Ok(net) => self.ipbase = net,
            Err(e) => self.record_error(format!("invalid ipbase '{cidr}': {e}")),
        }
        self
    }

    /// Set the IPv6 range used to automatically allocate addresses to hosts
    /// without an explicit IPv6 address.
    pub fn with_ipbase6(mut self, cidr: &str) -> Self {
        match cidr.parse::<Ipv6Net>() {
            Ok(net) => self.ipbase6 = Some(net),
            Err(e) => self.record_error(format!("invalid ipbase6 '{cidr}': {e}")),
        }
        self
    }

    pub fn with_mac_policy(mut self, policy: MacPolicy) -> Self {
        self.mac_policy = policy;
        self
    }

    /// Add static ARP/neighbour entries for all host pairs when deploying.
    pub fn with_static_arp(mut self, enabled: bool) -> Self {
        self.static_arp = enabled;
        self
    }

    pub fn with_controller(mut self, controller: ControllerSpec) -> Self {
        self.controller = controller;
        self
    }

    /// Add a NAT gateway node (`nat0`) connected to the first switch and set
    /// it as the default gateway for hosts without an explicit gateway.
    pub fn with_nat(mut self, enabled: bool) -> Self {
        self.nat = enabled;
        self
    }

    pub fn controller(&self) -> &ControllerSpec {
        &self.controller
    }

    pub fn nat(&self) -> bool {
        self.nat
    }

    pub fn nat_ip(&self) -> Option<IpAddr> {
        self.nat_ip
    }

    /// Override the subnet mask of every host. Useful for the CLI's
    /// `--prefixlen` option.
    pub fn with_prefix_len(mut self, prefix_len: u8) -> Self {
        if prefix_len == 0 || prefix_len > 128 {
            self.record_error(format!(
                "invalid prefix length /{prefix_len} (expected 1-128)"
            ));
            return self;
        }
        for host in &mut self.hosts {
            host.set_subnet_mask(prefix_len);
            if host.ipv6().is_some() {
                host.set_subnet_mask6(prefix_len);
            }
        }
        self
    }

    /// Replace the switch type of every switch. Used by the CLI's `--switch`
    /// override for templates and loaded topologies.
    pub fn override_switch_type(&mut self, switch_type: SwitchType) {
        for switch in &mut self.switches {
            switch.set_switch_type(switch_type.clone());
        }
    }

    /// Replace the parameters of every link with symmetric shaping.
    pub fn override_link_params(&mut self, params: LinkParams) {
        for link in &mut self.links {
            link.set_params(params.clone());
        }
    }

    pub fn set_host_gateway(&mut self, name: &str, gateway: IpAddr) -> bool {
        if let Some(host) = self.hosts.iter_mut().find(|host| host.name() == name) {
            host.set_gateway(gateway);
            true
        } else {
            false
        }
    }

    pub fn set_host_mac(&mut self, name: &str, mac: [u8; 6]) -> bool {
        if let Some(host) = self.hosts.iter_mut().find(|host| host.name() == name) {
            host.set_mac(mac);
            true
        } else {
            false
        }
    }

    /// Enable or disable forwarding inside a host namespace (router mode).
    pub fn set_host_forwarding(&mut self, name: &str, forwarding: bool) -> bool {
        if let Some(host) = self.hosts.iter_mut().find(|host| host.name() == name) {
            host.set_forwarding(forwarding);
            true
        } else {
            false
        }
    }

    /// Limit the total CPU time of a host's processes, in CPUs (`0.5` is half
    /// of one CPU). Requires cgroup v2.
    pub fn set_host_cpu(&mut self, name: &str, cpu: f64) -> bool {
        if let Some(host) = self.hosts.iter_mut().find(|host| host.name() == name) {
            host.set_cpu(cpu);
            true
        } else {
            false
        }
    }

    /// Set the OpenFlow datapath ID of an Open vSwitch switch.
    pub fn set_switch_dpid(&mut self, name: &str, dpid: u64) -> bool {
        match self.switches.iter_mut().find(|s| s.name() == name) {
            Some(switch) => {
                switch.set_dpid(dpid);
                true
            }
            None => false,
        }
    }

    /// Set a controller specification for one switch, overriding the
    /// topology-level controller.
    pub fn set_switch_controller(&mut self, name: &str, spec: &str) -> bool {
        match self.switches.iter_mut().find(|s| s.name() == name) {
            Some(switch) => {
                switch.set_controller(spec);
                true
            }
            None => false,
        }
    }

    /// Valid but probably unintended settings, for display to the user.
    pub fn warnings(&self) -> Vec<String> {
        let mut warnings = Vec::new();
        let bridges: Vec<&str> = self
            .switches
            .iter()
            .filter(|s| *s.switch_type() == SwitchType::LinuxBridge)
            .map(SwitchConfig::name)
            .collect();
        if let Some(target) = self.controller.target()
            && !bridges.is_empty()
        {
            warnings.push(format!(
                "controller {target} is not used by {}: Linux bridges do not support OpenFlow \
                 (use '--switch ovs' or 'switch_type: OpenvSwitch')",
                bridges.join(", ")
            ));
        }
        warnings
    }

    /// Set OVS VLAN tag/trunk configuration for the switch endpoint of a link.
    pub fn set_link_vlan(
        &mut self,
        node_a: &str,
        node_b: &str,
        tag: Option<u16>,
        trunks: &[u16],
    ) -> bool {
        let Some(link) = self.links.iter_mut().find(|link| {
            (link.node_a() == node_a && link.node_b() == node_b)
                || (link.node_a() == node_b && link.node_b() == node_a)
        }) else {
            return false;
        };
        link.set_vlan(tag, trunks.to_vec());
        true
    }

    pub fn set_host_ipv6(&mut self, name: &str, ipv6: IpAddr, prefix_len: u8) -> bool {
        if let Some(host) = self.hosts.iter_mut().find(|host| host.name() == name) {
            host.set_ipv6(ipv6);
            host.set_subnet_mask6(prefix_len);
            true
        } else {
            false
        }
    }

    pub fn mac_policy(&self) -> MacPolicy {
        self.mac_policy
    }

    pub fn static_arp(&self) -> bool {
        self.static_arp
    }

    pub fn ipbase6(&self) -> Option<Ipv6Net> {
        self.ipbase6
    }

    pub fn add_host(self, name: &str, ip: &str, subnet_mask: u8) -> Self {
        let (ip, embedded_mask) = match ip.split_once('/') {
            Some((ip, prefix)) => match prefix.parse::<u8>() {
                Ok(prefix) => (ip, Some(prefix)),
                Err(_) => {
                    let mut this = self;
                    this.record_error(format!("host '{name}' has invalid prefix '/{prefix}'"));
                    return this;
                }
            },
            None => (ip, None),
        };
        let parsed = match ip.parse::<IpAddr>() {
            Ok(ip) => Some(ip),
            Err(e) => {
                let mut this = self;
                this.record_error(format!("host '{name}' has invalid IP '{ip}': {e}"));
                return this;
            }
        };
        self.add_host_with_ip(name, parsed, embedded_mask.unwrap_or(subnet_mask))
    }

    /// Add a host without an explicit address. An address is allocated from
    /// the topology's ipbase during [`Topology::build`].
    pub fn add_host_auto(self, name: &str, subnet_mask: u8) -> Self {
        self.add_host_with_ip(name, None, subnet_mask)
    }

    fn add_host_with_ip(mut self, name: &str, ip: Option<IpAddr>, subnet_mask: u8) -> Self {
        if !self.claim_node_name(name) {
            return self;
        }
        match ip {
            Some(ip) => {
                let max_mask = if ip.is_ipv4() { 32 } else { 128 };
                if subnet_mask > max_mask {
                    self.record_error(format!(
                        "host '{name}' has subnet mask /{subnet_mask}, but {ip} supports at most /{max_mask}"
                    ));
                }
            }
            None if subnet_mask > 32 => {
                self.record_error(format!(
                    "host '{name}' has subnet mask /{subnet_mask}, but automatic addresses are IPv4 (max /32)"
                ));
            }
            None => {}
        }
        self.hosts.push(HostConfig::new(name, ip, subnet_mask));
        self
    }

    pub fn add_switch(mut self, name: &str, switch_type: SwitchType) -> Self {
        if !self.claim_node_name(name) {
            return self;
        }
        self.switches.push(SwitchConfig::new(name, switch_type));
        self
    }

    pub fn connect(self, node_a: &str, node_b: &str) -> Self {
        self.connect_with_params(node_a, node_b, LinkParams::default())
    }

    pub fn connect_with_params(mut self, node_a: &str, node_b: &str, params: LinkParams) -> Self {
        if node_a == node_b {
            self.record_error(format!("cannot link node '{node_a}' to itself"));
            return self;
        }
        self.links.push(LinkConfig::new(node_a, node_b, params));
        self
    }

    /// Connect two nodes with separate shaping parameters per direction.
    ///
    /// `a_to_b` shapes traffic leaving `node_a`; `b_to_a` shapes traffic
    /// leaving `node_b`.
    pub fn connect_directional(
        mut self,
        node_a: &str,
        node_b: &str,
        a_to_b: LinkParams,
        b_to_a: LinkParams,
    ) -> Self {
        if node_a == node_b {
            self.record_error(format!("cannot link node '{node_a}' to itself"));
            return self;
        }
        self.links
            .push(LinkConfig::new_directional(node_a, node_b, a_to_b, b_to_a));
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn hosts(&self) -> &[HostConfig] {
        &self.hosts
    }

    pub fn switches(&self) -> &[SwitchConfig] {
        &self.switches
    }

    pub fn links(&self) -> &[LinkConfig] {
        &self.links
    }

    pub fn ipbase(&self) -> Ipv4Net {
        self.ipbase
    }

    /// Parse a YAML topology file.
    pub fn from_yaml(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let contents = std::fs::read_to_string(path)?;
        Self::from_yaml_str(&contents).map_err(|e| match e {
            Error::Topology(msg) => Error::Topology(format!("{}: {msg}", path.display())),
            other => other,
        })
    }

    pub fn from_yaml_str(contents: &str) -> Result<Self> {
        let deserializer = serde_yaml_ng::Deserializer::from_str(contents);
        let file: FileTopology = serde_path_to_error::deserialize(deserializer)
            .map_err(|e| Error::Topology(format!("{}: {}", e.path(), e.inner())))?;

        let mut topo = Topology::new();
        if let Some(name) = file.name {
            topo = topo.with_name(&name);
        }
        if let Some(ipbase) = file.ipbase {
            topo = topo.with_ipbase(&ipbase);
        }
        if let Some(ipbase6) = file.ipbase6 {
            topo = topo.with_ipbase6(&ipbase6);
        }
        if let Some(arp) = file.arp {
            topo = topo.with_static_arp(arp);
        }
        if let Some(controller) = file.controller {
            match ControllerSpec::parse(&controller) {
                Ok(spec) => topo = topo.with_controller(spec),
                Err(e) => topo.record_error(e),
            }
        }
        if let Some(nat) = file.nat {
            topo = topo.with_nat(nat);
        }

        for node in file.nodes {
            let kind = node.node_type.unwrap_or_else(|| {
                if node.switch_type.is_some() {
                    "switch".to_string()
                } else {
                    "host".to_string()
                }
            });
            let is_switch = kind.eq_ignore_ascii_case("switch");
            for (field, present, for_switch) in [
                ("ip", node.ip.is_some(), false),
                ("ipv6", node.ipv6.is_some(), false),
                ("subnet_mask", node.subnet_mask.is_some(), false),
                ("gateway", node.gateway.is_some(), false),
                ("mac", node.mac.is_some(), false),
                ("forwarding", node.forwarding.is_some(), false),
                ("cpu", node.cpu.is_some(), false),
                ("switch_type", node.switch_type.is_some(), true),
                ("controller", node.controller.is_some(), true),
                ("dpid", node.dpid.is_some(), true),
            ] {
                if present && is_switch != for_switch {
                    topo.record_error(format!(
                        "node '{}': '{field}' only applies to {}",
                        node.name,
                        if for_switch { "switches" } else { "hosts" }
                    ));
                }
            }
            if kind.eq_ignore_ascii_case("host") {
                let ipv6 = match node.ipv6 {
                    Some(value) => match value.parse::<Ipv6Addr>() {
                        Ok(ip) => Some(ip),
                        Err(e) => {
                            topo.record_error(format!(
                                "host '{}' has invalid IPv6 '{value}': {e}",
                                node.name
                            ));
                            None
                        }
                    },
                    None => None,
                };
                let gateway = match node.gateway {
                    Some(value) => match value.parse::<IpAddr>() {
                        Ok(ip) => Some(ip),
                        Err(e) => {
                            topo.record_error(format!(
                                "host '{}' has invalid gateway '{value}': {e}",
                                node.name
                            ));
                            None
                        }
                    },
                    None => None,
                };
                let mac = match node.mac {
                    Some(value) => match parse_mac(&value) {
                        Ok(mac) => Some(mac),
                        Err(message) => {
                            topo.record_error(format!("host '{}': {message}", node.name));
                            None
                        }
                    },
                    None => None,
                };
                let existing = topo.hosts.len();
                match node.ip {
                    Some(ip) => {
                        topo = topo.add_host(&node.name, &ip, node.subnet_mask.unwrap_or(8));
                    }
                    None => {
                        topo = topo.add_host_auto(&node.name, node.subnet_mask.unwrap_or(8));
                    }
                }
                if topo.hosts.len() > existing
                    && let Some(host) = topo.hosts.last_mut()
                {
                    if let Some(ipv6) = ipv6 {
                        host.set_ipv6(IpAddr::V6(ipv6));
                        if let Some(prefix) = node.subnet_mask {
                            host.set_subnet_mask6(prefix);
                        }
                    }
                    if let Some(gateway) = gateway {
                        host.set_gateway(gateway);
                    }
                    if let Some(mac) = mac {
                        host.set_mac(mac);
                    }
                    if let Some(forwarding) = node.forwarding {
                        host.set_forwarding(forwarding);
                    }
                    if let Some(cpu) = node.cpu {
                        host.set_cpu(cpu);
                    }
                }
            } else if is_switch {
                let switch_type = match node
                    .switch_type
                    .as_deref()
                    .unwrap_or("linux_bridge")
                    .to_ascii_lowercase()
                    .replace(['_', '-'], "")
                    .as_str()
                {
                    "linuxbridge" | "bridge" => SwitchType::LinuxBridge,
                    "openvswitch" | "ovs" => SwitchType::OpenvSwitch { controller: None },
                    other => {
                        topo.record_error(format!(
                            "switch '{}' has unknown switch_type '{other}'",
                            node.name
                        ));
                        SwitchType::LinuxBridge
                    }
                };
                let existing = topo.switches.len();
                topo = topo.add_switch(&node.name, switch_type);
                if topo.switches.len() > existing {
                    if let Some(controller) = &node.controller {
                        topo.set_switch_controller(&node.name, controller);
                    }
                    let dpid = match node.dpid {
                        Some(FileDpid::Number(dpid)) => Some(Ok(dpid)),
                        Some(FileDpid::Text(text)) => Some(parse_dpid(&text)),
                        None => None,
                    };
                    match dpid {
                        Some(Ok(dpid)) => {
                            topo.set_switch_dpid(&node.name, dpid);
                        }
                        Some(Err(e)) => topo.record_error(format!("switch '{}': {e}", node.name)),
                        None => {}
                    }
                }
            } else {
                topo.record_error(format!(
                    "node '{}' has unknown type '{}' (expected Host or Switch)",
                    node.name, kind
                ));
            }
        }

        for link in file.links {
            let forward = FileLinkParams {
                bandwidth: link.bandwidth,
                delay: link.delay,
                jitter: link.jitter,
                loss: link.loss,
                corrupt: link.corrupt,
                reorder: link.reorder,
                duplicate: link.duplicate,
                max_queue_size: link.max_queue_size,
            };
            let params = match forward.clone().into_params() {
                Ok(params) => params,
                Err(e) => {
                    topo.record_error(format!("link {} <-> {}: {e}", link.node_a, link.node_b));
                    continue;
                }
            };
            if let Some(reverse_file) = link.reverse {
                // Reverse-direction fields override the symmetric parameters
                // field-by-field, so `bw`/`delay` remain shared unless
                // explicitly overridden.
                let mut reverse = params.clone();
                match reverse_file.apply_overrides(&mut reverse) {
                    Ok(()) => {
                        topo =
                            topo.connect_directional(&link.node_a, &link.node_b, params, reverse);
                    }
                    Err(e) => {
                        topo.record_error(format!(
                            "link {} <-> {} reverse: {e}",
                            link.node_a, link.node_b
                        ));
                    }
                }
            } else {
                topo = topo.connect_with_params(&link.node_a, &link.node_b, params);
            }
            let trunks = link.vlan_trunks.unwrap_or_default();
            if let Some(tag) = link.vlan
                && tag > 4095
            {
                topo.record_error(format!(
                    "link {} <-> {}: vlan tag must be between 0 and 4095",
                    link.node_a, link.node_b
                ));
            } else if trunks.iter().any(|vlan| *vlan > 4095) {
                topo.record_error(format!(
                    "link {} <-> {}: vlan_trunks entries must be between 0 and 4095",
                    link.node_a, link.node_b
                ));
            } else if (link.vlan.is_some() || !trunks.is_empty())
                && let Some(last) = topo.links.last_mut()
                && last.node_a() == link.node_a
                && last.node_b() == link.node_b
            {
                last.set_vlan(link.vlan, trunks);
            }
        }

        Ok(topo)
    }

    /// Validate the topology, allocate missing addresses, and return an
    /// immutable, deployable topology.
    pub fn build(mut self) -> Result<Self> {
        if !self.errors.is_empty() {
            return Err(Error::Topology(self.errors.join("; ")));
        }

        if self.hosts.is_empty() {
            return Err(Error::Topology("topology has no hosts".to_string()));
        }

        for switch in &self.switches {
            if switch.name().len() > 15 {
                return Err(Error::Topology(format!(
                    "switch name '{}' is longer than the 15-character interface limit",
                    switch.name()
                )));
            }
        }

        for host in &self.hosts {
            if let Some(ip) = host.ip() {
                let max_mask = if ip.is_ipv4() { 32 } else { 128 };
                if host.subnet_mask() > max_mask || host.subnet_mask() == 0 {
                    return Err(Error::Topology(format!(
                        "host '{}' has invalid subnet mask /{} for {ip} (expected 1-{max_mask})",
                        host.name(),
                        host.subnet_mask()
                    )));
                }
            } else if host.subnet_mask() == 0 || host.subnet_mask() > 32 {
                return Err(Error::Topology(format!(
                    "host '{}' has invalid subnet mask /{} for IPv4 (expected 1-32)",
                    host.name(),
                    host.subnet_mask()
                )));
            }
            if let Some(ipv6) = host.ipv6() {
                let max_mask = if ipv6.is_ipv6() { 128 } else { 32 };
                if host.subnet_mask6() > max_mask || host.subnet_mask6() == 0 {
                    return Err(Error::Topology(format!(
                        "host '{}' has invalid IPv6 subnet mask /{} for {ipv6}",
                        host.name(),
                        host.subnet_mask6()
                    )));
                }
            }
            if let Some(cpu) = host.cpu()
                && !(MIN_HOST_CPU..=MAX_HOST_CPU).contains(&cpu)
            {
                return Err(Error::Topology(format!(
                    "host '{}' has invalid cpu limit {cpu} (expected {MIN_HOST_CPU}-{MAX_HOST_CPU} CPUs)",
                    host.name()
                )));
            }
        }

        for link in &self.links {
            for node in [link.node_a(), link.node_b()] {
                if !self.node_names.contains(node) {
                    return Err(Error::Topology(format!(
                        "link references unknown node '{node}'"
                    )));
                }
            }
            validate_link_params(link.params()).map_err(|message| {
                Error::Topology(format!(
                    "link {} <-> {}: {message}",
                    link.node_a(),
                    link.node_b()
                ))
            })?;
            validate_link_params(link.reverse_params()).map_err(|message| {
                Error::Topology(format!(
                    "link {} <-> {} reverse: {message}",
                    link.node_a(),
                    link.node_b()
                ))
            })?;
        }

        self.assign_missing_ips()?;
        self.assign_missing_ipv6()?;
        self.assign_nat()?;
        self.validate_interface_names()?;
        self.validate_switch_controllers()?;
        self.validate_link_vlans()?;
        self.assign_dpids()?;

        let mut seen = HashSet::new();
        for host in &self.hosts {
            if let Some(ip) = host.ip()
                && !seen.insert(ip)
            {
                return Err(Error::Topology(format!(
                    "duplicate IP address {ip} (used by host '{}')",
                    host.name()
                )));
            }
        }
        let mut seen6 = HashSet::new();
        for host in &self.hosts {
            if let Some(ipv6) = host.ipv6()
                && !seen6.insert(ipv6)
            {
                return Err(Error::Topology(format!(
                    "duplicate IPv6 address {ipv6} (used by host '{}')",
                    host.name()
                )));
            }
        }

        Ok(self)
    }

    fn validate_switch_controllers(&self) -> Result<()> {
        for switch in &self.switches {
            let fail = |message: &str| {
                Err(Error::Topology(format!(
                    "switch '{}': {message}",
                    switch.name()
                )))
            };
            let target = match switch.controller_target(&ControllerSpec::None) {
                Ok(target) => target,
                Err(message) => return fail(&message),
            };
            if *switch.switch_type() == SwitchType::LinuxBridge
                && (target.is_some() || switch.dpid().is_some())
            {
                return fail(
                    "'controller' and 'dpid' need an Open vSwitch switch \
                     (set 'switch_type: OpenvSwitch' or use '--switch ovs')",
                );
            }
        }
        Ok(())
    }

    /// VLAN settings apply to the switch port of a host/switch link, and only
    /// Open vSwitch supports them.
    fn validate_link_vlans(&self) -> Result<()> {
        for link in &self.links {
            if link.vlan_tag().is_none() && link.vlan_trunks().is_empty() {
                continue;
            }
            let switch = |name: &str| self.switches.iter().find(|s| s.name() == name);
            let message = match (switch(link.node_a()), switch(link.node_b())) {
                (Some(_), Some(_)) => {
                    "VLAN settings need a link between a host and a switch; links between \
                     Open vSwitch switches carry all VLANs without them"
                }
                (None, None) => "VLAN settings need an Open vSwitch switch on one end",
                (Some(switch), None) | (None, Some(switch))
                    if *switch.switch_type() == SwitchType::LinuxBridge =>
                {
                    "VLAN settings need an Open vSwitch switch \
                     (set 'switch_type: OpenvSwitch' or use '--switch ovs')"
                }
                _ => continue,
            };
            return Err(Error::Topology(format!(
                "link {} <-> {}: {message}",
                link.node_a(),
                link.node_b()
            )));
        }
        Ok(())
    }

    /// Give every Open vSwitch switch a stable datapath ID, so controllers can
    /// recognise it across runs. Explicit IDs win, then the first number in the
    /// name (`s1` is 1), then the lowest free number.
    fn assign_dpids(&mut self) -> Result<()> {
        let mut used = HashSet::new();
        for switch in &self.switches {
            let Some(dpid) = switch.dpid() else {
                continue;
            };
            if dpid == 0 {
                return Err(Error::Topology(format!(
                    "switch '{}': dpid must not be zero",
                    switch.name()
                )));
            }
            if !used.insert(dpid) {
                return Err(Error::Topology(format!(
                    "duplicate dpid {dpid:016x} (used by switch '{}')",
                    switch.name()
                )));
            }
        }
        let needs_dpid = |switch: &SwitchConfig| {
            switch.dpid().is_none() && *switch.switch_type() != SwitchType::LinuxBridge
        };
        for switch in self.switches.iter_mut().filter(|s| needs_dpid(s)) {
            if let Some(dpid) = number_in_name(switch.name())
                && used.insert(dpid)
            {
                switch.set_dpid(dpid);
            }
        }
        let mut next = 1;
        for switch in self.switches.iter_mut().filter(|s| needs_dpid(s)) {
            while !used.insert(next) {
                next += 1;
            }
            switch.set_dpid(next);
        }
        Ok(())
    }

    /// Validate that generated veth interface names fit the kernel limit.
    ///
    /// Ports follow the deployment convention: host interfaces start at 0 and
    /// switch interfaces start at 1. Catching this during `build()` gives a
    /// clean configuration error instead of a partial deployment that has to be
    /// torn down.
    fn validate_interface_names(&self) -> Result<()> {
        let mut ports: std::collections::HashMap<&str, u16> = std::collections::HashMap::new();
        for host in &self.hosts {
            ports.insert(host.name(), 0);
        }
        for switch in &self.switches {
            ports.insert(switch.name(), 1);
        }
        for link in &self.links {
            for node in [link.node_a(), link.node_b()] {
                let port = ports
                    .get_mut(node)
                    .ok_or_else(|| Error::Topology(format!("unknown node '{node}'")))?;
                let iface = format!("{node}-eth{port}");
                if iface.len() > 15 {
                    return Err(Error::Topology(format!(
                        "interface name '{iface}' for node '{node}' is longer than the 15-character limit"
                    )));
                }
                *port = port
                    .checked_add(1)
                    .ok_or_else(|| Error::Topology(format!("too many interfaces on '{node}'")))?;
            }
        }
        Ok(())
    }

    fn assign_missing_ips(&mut self) -> Result<()> {
        let mut used: HashSet<IpAddr> = self.hosts.iter().filter_map(HostConfig::ip).collect();
        let base = u32::from(self.ipbase.network());
        let prefix = self.ipbase.prefix_len();
        let host_bits = 32u32.saturating_sub(prefix as u32);
        // /31 and /32 have no traditional network/broadcast reservation; every
        // address in the prefix is usable. Smaller prefixes skip the network
        // and broadcast addresses.
        let max_offset = if prefix >= 31 {
            1u64 << host_bits
        } else {
            (1u64 << host_bits) - 1
        };

        let mut offset = if prefix >= 31 { 0u64 } else { 1u64 };
        for host in &mut self.hosts {
            if host.ip().is_some() {
                continue;
            }
            let mut candidate = None;
            while offset < max_offset {
                let ip = Ipv4Addr::from(base.wrapping_add(offset as u32));
                offset += 1;
                if used.contains(&IpAddr::V4(ip)) {
                    continue;
                }
                candidate = Some(ip);
                break;
            }
            let Some(ip) = candidate else {
                return Err(Error::Topology(format!(
                    "ipbase {} does not contain enough addresses for all hosts",
                    self.ipbase
                )));
            };
            used.insert(IpAddr::V4(ip));
            host.set_ip(IpAddr::V4(ip));
        }
        Ok(())
    }

    fn assign_missing_ipv6(&mut self) -> Result<()> {
        let Some(net) = self.ipbase6 else {
            return Ok(());
        };
        let mut used: HashSet<IpAddr> = self.hosts.iter().filter_map(HostConfig::ipv6).collect();
        let base = u128::from(net.network());
        let prefix = net.prefix_len();
        let host_bits = 128u32.saturating_sub(prefix as u32);
        let max_offset = if prefix >= 127 {
            1u128 << host_bits
        } else if host_bits >= 128 {
            u128::MAX
        } else {
            (1u128 << host_bits) - 1
        };
        let mut offset = if prefix >= 127 { 0u128 } else { 1u128 };
        for host in &mut self.hosts {
            if host.ipv6().is_some() {
                continue;
            }
            let mut candidate = None;
            while offset < max_offset {
                let ip = Ipv6Addr::from(base.wrapping_add(offset));
                offset += 1;
                if used.contains(&IpAddr::V6(ip)) {
                    continue;
                }
                candidate = Some(ip);
                break;
            }
            let Some(ip) = candidate else {
                return Err(Error::Topology(format!(
                    "ipbase6 {net} does not contain enough addresses for all hosts"
                )));
            };
            used.insert(IpAddr::V6(ip));
            host.set_ipv6(IpAddr::V6(ip));
            host.set_subnet_mask6(prefix);
        }
        Ok(())
    }

    fn assign_nat(&mut self) -> Result<()> {
        if !self.nat || self.nat_ip.is_some() {
            return Ok(());
        }
        let Some(switch) = self.switches.first() else {
            return Err(Error::Topology(
                "--nat requires at least one switch to attach the NAT gateway".into(),
            ));
        };
        if self.node_names.contains("nat0") {
            return Err(Error::Topology(
                "topology already contains a node named 'nat0'".into(),
            ));
        }
        let switch_name = switch.name().to_string();
        let used: HashSet<IpAddr> = self.hosts.iter().filter_map(HostConfig::ip).collect();
        let base = u32::from(self.ipbase.network());
        let prefix = self.ipbase.prefix_len();
        let host_bits = 32u32.saturating_sub(prefix as u32);
        let max_offset = if prefix >= 31 {
            1u64 << host_bits
        } else {
            (1u64 << host_bits) - 1
        };
        let mut offset = if prefix >= 31 { 0u64 } else { 1u64 };
        let mut chosen = None;
        while offset < max_offset {
            let candidate = Ipv4Addr::from(base.wrapping_add(offset as u32));
            offset += 1;
            if used.contains(&IpAddr::V4(candidate)) {
                continue;
            }
            chosen = Some(candidate);
            break;
        }
        let nat_ip = chosen.ok_or_else(|| {
            Error::Topology(format!(
                "ipbase {} does not contain a free address for the NAT gateway",
                self.ipbase
            ))
        })?;
        let mask = self
            .hosts
            .first()
            .map(HostConfig::subnet_mask)
            .unwrap_or(self.ipbase.prefix_len())
            .clamp(1, 32);
        self.node_names.insert("nat0".to_string());
        for host in &mut self.hosts {
            if host.gateway().is_none() {
                host.set_gateway(IpAddr::V4(nat_ip));
            }
        }
        let nat_host = HostConfig::new("nat0", Some(IpAddr::V4(nat_ip)), mask);
        self.hosts.push(nat_host);
        self.links
            .push(LinkConfig::new("nat0", &switch_name, LinkParams::default()));
        self.nat_ip = Some(IpAddr::V4(nat_ip));
        Ok(())
    }

    fn claim_node_name(&mut self, name: &str) -> bool {
        if !valid_node_name(name) {
            self.record_error(format!(
                "invalid node name '{name}' (use letters, digits, '.', '_' or '-')"
            ));
            return false;
        }
        if !self.node_names.insert(name.to_string()) {
            self.record_error(format!("node name '{name}' already exists in topology"));
            return false;
        }
        true
    }

    fn record_error(&mut self, message: impl Into<String>) {
        self.errors.push(message.into());
    }
}

/// First run of digits in a node name, if it is a usable datapath ID.
fn number_in_name(name: &str) -> Option<u64> {
    name.split(|c: char| !c.is_ascii_digit())
        .find(|digits| !digits.is_empty())?
        .parse()
        .ok()
        .filter(|number| *number != 0)
}

/// Parse a textual datapath ID. Only unambiguous hexadecimal is accepted:
/// a `0x` prefix, or all 16 digits, optionally separated by colons.
fn parse_dpid(value: &str) -> std::result::Result<u64, String> {
    let digits = match value.strip_prefix("0x") {
        Some(digits) => digits.to_string(),
        None => Some(value.replace(':', ""))
            .filter(|digits| digits.len() == 16)
            .unwrap_or_default(),
    };
    Some(digits)
        .filter(|digits| digits.chars().all(|c| c.is_ascii_hexdigit()))
        .and_then(|digits| u64::from_str_radix(&digits, 16).ok())
        .ok_or_else(|| {
            format!("invalid dpid '{value}' (use a number, 0x-prefixed hex or 16 hex digits)")
        })
}

fn valid_node_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name != "."
        && name != ".."
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

pub(crate) fn validate_link_params(params: &LinkParams) -> std::result::Result<(), String> {
    if let Some(bandwidth) = params.bandwidth_kbps
        && bandwidth == 0
    {
        return Err("bandwidth must be greater than zero".into());
    }
    for (name, value) in [
        ("loss", params.loss),
        ("corrupt", params.corrupt),
        ("reorder", params.reorder),
        ("duplicate", params.duplicate),
    ] {
        if let Some(value) = value
            && (!value.is_finite() || !(0.0..=100.0).contains(&value))
        {
            return Err(format!("{name} must be between 0 and 100 percent"));
        }
    }
    if params.jitter.is_some() && params.delay.is_none() {
        return Err("jitter requires delay".into());
    }
    if params.reorder.is_some() && params.delay.is_none() {
        return Err("reorder requires delay".into());
    }
    if let Some(limit) = params.max_queue_size
        && limit == 0
    {
        return Err("max_queue_size must be greater than zero".into());
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileTopology {
    name: Option<String>,
    ipbase: Option<String>,
    ipbase6: Option<String>,
    arp: Option<bool>,
    controller: Option<String>,
    nat: Option<bool>,
    nodes: Vec<FileNode>,
    #[serde(default)]
    links: Vec<FileLink>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileNode {
    name: String,
    #[serde(rename = "type")]
    node_type: Option<String>,
    ip: Option<String>,
    ipv6: Option<String>,
    subnet_mask: Option<u8>,
    gateway: Option<String>,
    mac: Option<String>,
    forwarding: Option<bool>,
    cpu: Option<f64>,
    switch_type: Option<String>,
    controller: Option<String>,
    dpid: Option<FileDpid>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum FileDpid {
    Number(u64),
    Text(String),
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileLink {
    #[serde(alias = "a")]
    node_a: String,
    #[serde(alias = "b")]
    node_b: String,
    #[serde(alias = "bw")]
    bandwidth: Option<f64>,
    delay: Option<String>,
    jitter: Option<String>,
    loss: Option<f64>,
    corrupt: Option<f64>,
    reorder: Option<f64>,
    #[serde(alias = "dup")]
    duplicate: Option<f64>,
    max_queue_size: Option<u32>,
    /// Optional OVS VLAN tag applied to the switch endpoint port.
    vlan: Option<u16>,
    /// Optional OVS trunk VLAN list applied to the switch endpoint port.
    vlan_trunks: Option<Vec<u16>>,
    /// Optional b -> a overrides applied on top of the symmetric fields.
    reverse: Option<FileLinkParams>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileLinkParams {
    #[serde(alias = "bw")]
    bandwidth: Option<f64>,
    delay: Option<String>,
    jitter: Option<String>,
    loss: Option<f64>,
    corrupt: Option<f64>,
    reorder: Option<f64>,
    #[serde(alias = "dup")]
    duplicate: Option<f64>,
    max_queue_size: Option<u32>,
}

impl FileLinkParams {
    fn into_params(self) -> Result<LinkParams> {
        let bandwidth_kbps = match self.bandwidth {
            Some(bw) if !bw.is_finite() || bw <= 0.0 => {
                return Err(Error::Topology(
                    "bandwidth must be a finite number greater than zero".into(),
                ));
            }
            Some(bw) => Some((bw * 1000.0).round() as u64),
            None => None,
        };
        let delay = self.delay.map(|d| parse_duration(&d)).transpose()?;
        let jitter = self.jitter.map(|d| parse_duration(&d)).transpose()?;
        for (name, value) in [
            ("loss", self.loss),
            ("corrupt", self.corrupt),
            ("reorder", self.reorder),
            ("duplicate", self.duplicate),
        ] {
            if let Some(value) = value
                && (!value.is_finite() || !(0.0..=100.0).contains(&value))
            {
                return Err(Error::Topology(format!(
                    "{name} must be between 0 and 100 percent"
                )));
            }
        }
        if jitter.is_some() && delay.is_none() {
            return Err(Error::Topology("jitter requires delay".into()));
        }
        if self.max_queue_size == Some(0) {
            return Err(Error::Topology(
                "max_queue_size must be greater than zero".into(),
            ));
        }
        Ok(LinkParams {
            bandwidth_kbps,
            delay,
            jitter,
            loss: self.loss,
            corrupt: self.corrupt,
            reorder: self.reorder,
            duplicate: self.duplicate,
            max_queue_size: self.max_queue_size,
        })
    }

    fn apply_overrides(self, target: &mut LinkParams) -> Result<()> {
        if let Some(bw) = self.bandwidth {
            if !bw.is_finite() || bw <= 0.0 {
                return Err(Error::Topology(
                    "bandwidth must be a finite number greater than zero".into(),
                ));
            }
            target.bandwidth_kbps = Some((bw * 1000.0).round() as u64);
        }
        if let Some(delay) = self.delay {
            target.delay = Some(parse_duration(&delay)?);
        }
        if let Some(jitter) = self.jitter {
            target.jitter = Some(parse_duration(&jitter)?);
        }
        if let Some(loss) = self.loss {
            target.loss = Some(loss);
        }
        if let Some(corrupt) = self.corrupt {
            target.corrupt = Some(corrupt);
        }
        if let Some(reorder) = self.reorder {
            target.reorder = Some(reorder);
        }
        if let Some(duplicate) = self.duplicate {
            target.duplicate = Some(duplicate);
        }
        if let Some(limit) = self.max_queue_size {
            target.max_queue_size = Some(limit);
        }
        validate_link_params(target).map_err(Error::Topology)?;
        Ok(())
    }
}

/// Parse a MAC address such as `00:11:22:33:44:55` or
/// `00-11-22-33-44-55`.
pub fn parse_mac(value: &str) -> std::result::Result<[u8; 6], String> {
    let parts: Vec<&str> = value.split([':', '-']).collect();
    if parts.len() != 6 {
        return Err(format!(
            "invalid MAC address '{value}' (expected six octets separated by ':' or '-')"
        ));
    }
    let mut mac = [0u8; 6];
    for (index, part) in parts.iter().enumerate() {
        if part.len() != 2 {
            return Err(format!("invalid MAC address '{value}'"));
        }
        mac[index] =
            u8::from_str_radix(part, 16).map_err(|_| format!("invalid MAC address '{value}'"))?;
    }
    Ok(mac)
}

/// Parse a link-parameter specification such as
/// `bw=10,delay=5ms,loss=1` or `tc,bw=10,delay=5ms`.
pub fn parse_link_params(spec: &str) -> Result<LinkParams> {
    Ok(parse_link_params_directional(spec)?.0)
}

/// Parse a link-parameter specification with optional reverse-direction
/// overrides prefixed with `rev_` or `reverse_`.
///
/// For example `bw=10,delay=5ms,rev_delay=25ms,rev_loss=1` shapes
/// node_a -> node_b at 10 Mbps / 5 ms and node_b -> node_a at 10 Mbps / 25 ms
/// with 1% loss. Reverse keys override the symmetric fields one by one.
pub fn parse_link_params_directional(spec: &str) -> Result<(LinkParams, Option<LinkParams>)> {
    let mut params = LinkParams::default();
    let mut reverse_updates = FileLinkParams::default();
    let mut has_reverse = false;
    let mut saw_item = false;
    for item in spec.split(',') {
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        let Some((key, value)) = item.split_once('=') else {
            if !saw_item
                && matches!(
                    item.to_ascii_lowercase().as_str(),
                    "tc" | "tclink" | "netem" | "link"
                )
            {
                continue;
            }
            return Err(Error::Topology(format!(
                "invalid link parameter '{item}' (expected key=value)"
            )));
        };
        let key = key.trim();
        let value = value.trim();
        let (is_reverse, key) = if let Some(rest) = key.strip_prefix("rev_") {
            (true, rest)
        } else if let Some(rest) = key.strip_prefix("reverse_") {
            (true, rest)
        } else {
            (false, key)
        };
        if is_reverse {
            has_reverse = true;
            match key {
                "bw" | "bandwidth" => {
                    reverse_updates.bandwidth = Some(parse_bandwidth_mbps(value)?);
                }
                "delay" => reverse_updates.delay = Some(value.to_string()),
                "jitter" => reverse_updates.jitter = Some(value.to_string()),
                "loss" => reverse_updates.loss = Some(parse_percent(value, "loss")?),
                "corrupt" => reverse_updates.corrupt = Some(parse_percent(value, "corrupt")?),
                "reorder" => reverse_updates.reorder = Some(parse_percent(value, "reorder")?),
                "duplicate" | "dup" => {
                    reverse_updates.duplicate = Some(parse_percent(value, "duplicate")?)
                }
                "max_queue_size" | "max_queue" | "limit" => {
                    let limit: u32 = value.parse().map_err(|_| {
                        Error::Topology(format!("invalid max_queue_size '{value}'"))
                    })?;
                    if limit == 0 {
                        return Err(Error::Topology(
                            "max_queue_size must be greater than zero".into(),
                        ));
                    }
                    reverse_updates.max_queue_size = Some(limit);
                }
                other => {
                    return Err(Error::Topology(format!(
                        "unknown reverse link parameter '{other}' (use bw, delay, jitter, loss, corrupt, reorder, max_queue_size)"
                    )));
                }
            }
        } else {
            match key {
                "bw" | "bandwidth" => {
                    let mbps = parse_bandwidth_mbps(value)?;
                    params.bandwidth_kbps = Some((mbps * 1000.0).round() as u64);
                }
                "delay" => params.delay = Some(parse_duration(value)?),
                "jitter" => params.jitter = Some(parse_duration(value)?),
                "loss" => params.loss = Some(parse_percent(value, "loss")?),
                "corrupt" => params.corrupt = Some(parse_percent(value, "corrupt")?),
                "reorder" => params.reorder = Some(parse_percent(value, "reorder")?),
                "duplicate" | "dup" => params.duplicate = Some(parse_percent(value, "duplicate")?),
                "max_queue_size" | "max_queue" | "limit" => {
                    let limit: u32 = value.parse().map_err(|_| {
                        Error::Topology(format!("invalid max_queue_size '{value}'"))
                    })?;
                    if limit == 0 {
                        return Err(Error::Topology(
                            "max_queue_size must be greater than zero".into(),
                        ));
                    }
                    params.max_queue_size = Some(limit);
                }
                other => {
                    return Err(Error::Topology(format!(
                        "unknown link parameter '{other}' (use bw, delay, jitter, loss, corrupt, reorder, max_queue_size, or rev_* overrides)"
                    )));
                }
            }
        }
        saw_item = true;
    }
    validate_link_params(&params).map_err(Error::Topology)?;
    let reverse = if has_reverse {
        let mut reverse = params.clone();
        reverse_updates.apply_overrides(&mut reverse)?;
        Some(reverse)
    } else {
        None
    };
    Ok((params, reverse))
}

fn parse_bandwidth_mbps(value: &str) -> Result<f64> {
    let mbps: f64 = value
        .parse()
        .map_err(|_| Error::Topology(format!("invalid bandwidth '{value}'")))?;
    if !mbps.is_finite() || mbps <= 0.0 {
        return Err(Error::Topology(
            "bandwidth must be a finite number greater than zero".into(),
        ));
    }
    Ok(mbps)
}

fn parse_percent(value: &str, name: &str) -> Result<f64> {
    let value = value.trim_end_matches('%');
    let percent: f64 = value
        .parse()
        .map_err(|_| Error::Topology(format!("invalid {name} percentage '{value}'")))?;
    if !percent.is_finite() || !(0.0..=100.0).contains(&percent) {
        return Err(Error::Topology(format!(
            "{name} must be between 0 and 100 percent"
        )));
    }
    Ok(percent)
}

/// Parse durations such as `5ms`, `250us`, `1.5s`, or a bare number of
/// milliseconds.
pub fn parse_duration(value: &str) -> Result<Duration> {
    let value = value.trim();
    if value.is_empty() {
        return Err(Error::Topology("empty duration".into()));
    }
    let (number, unit) = value.split_at(
        value
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .unwrap_or(value.len()),
    );
    let number: f64 = number
        .parse()
        .map_err(|_| Error::Topology(format!("invalid duration '{value}'")))?;
    if !number.is_finite() || number < 0.0 {
        return Err(Error::Topology(format!("invalid duration '{value}'")));
    }
    let seconds = match unit.trim() {
        "" | "ms" => number / 1000.0,
        "us" | "µs" => number / 1_000_000.0,
        "ns" => number / 1_000_000_000.0,
        "s" | "sec" => number,
        other => {
            return Err(Error::Topology(format!(
                "invalid duration unit '{other}' (use us, ms, s)"
            )));
        }
    };
    Ok(Duration::from_secs_f64(seconds))
}

impl fmt::Display for HostConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.ip() {
            Some(ip) => write!(f, "{} {ip}/{}", self.name(), self.subnet_mask())?,
            None => write!(f, "{} (no address)", self.name())?,
        }
        match self.cpu() {
            Some(cpu) => write!(f, " (cpu {cpu})"),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const YAML: &str = r#"
name: demo
ipbase: 10.1.0.0/16
nodes:
  - name: h1
    type: Host
    ip: 10.1.0.1
    subnet_mask: 16
  - name: h2
    type: host
    subnet_mask: 24
  - name: s1
    type: Switch
    switch_type: LinuxBridge
links:
  - node_a: h1
    node_b: s1
    bw: 10
    delay: 5ms
    loss: 1
  - node_a: h2
    node_b: s1
"#;

    #[test]
    fn parses_yaml_and_allocates_ip() {
        let topo = Topology::from_yaml_str(YAML).unwrap().build().unwrap();
        assert_eq!(topo.name(), "demo");
        assert_eq!(topo.hosts().len(), 2);
        assert_eq!(topo.switches().len(), 1);
        assert_eq!(topo.links().len(), 2);
        assert_eq!(
            topo.hosts()[1].ip(),
            Some("10.1.0.2".parse().unwrap()),
            "10.1.0.1 is taken, so allocation should skip it"
        );
        let params = topo.links()[0].params();
        assert_eq!(params.bandwidth_kbps, Some(10_000));
        assert_eq!(params.delay, Some(Duration::from_millis(5)));
    }

    fn ovs_topology(switches: &str) -> Result<Topology> {
        Topology::from_yaml_str(&format!(
            "nodes:\n  - name: h1\n    ip: 10.0.0.1\n{switches}"
        ))?
        .build()
    }

    #[test]
    fn dpids_are_stable_and_configurable() {
        let topology = ovs_topology(
            "  - {name: s2, switch_type: ovs}
  - {name: s1, switch_type: ovs}
  - {name: core, switch_type: ovs}
  - {name: sw2, switch_type: ovs}
  - {name: a, switch_type: ovs, dpid: 10}
  - {name: b, switch_type: ovs, dpid: \"0x1f\"}
  - {name: c, switch_type: ovs, dpid: 0000000000000010}
  - {name: d, switch_type: ovs, dpid: \"00:00:00:00:00:00:00:20\"}
  - {name: br1, switch_type: bridge}
",
        )
        .unwrap();
        let dpids: Vec<_> = topology.switches().iter().map(|s| s.dpid()).collect();
        let expected = [2, 1, 3, 4, 10, 0x1f, 0x10, 0x20].map(Some);
        assert_eq!(dpids[..8], expected);
        assert_eq!(dpids[8], None);
        // Building again, as deployment does, must not change anything.
        let again = topology.build().unwrap();
        assert_eq!(again.switches()[2].dpid(), Some(3));
    }

    #[test]
    fn invalid_dpids_are_rejected() {
        for switches in [
            "  - {name: s1, switch_type: ovs, dpid: 0}\n",
            "  - {name: s1, switch_type: ovs, dpid: \"12\"}\n",
            "  - {name: s1, switch_type: ovs, dpid: \"0x\"}\n",
            "  - {name: s1, switch_type: bridge, dpid: 1}\n",
            "  - {name: a, switch_type: ovs, dpid: 5}\n  - {name: b, switch_type: ovs, dpid: 5}\n",
        ] {
            assert!(ovs_topology(switches).is_err(), "{switches}");
        }
    }

    #[test]
    fn switch_controllers_are_parsed_and_override_the_default() {
        let topology = ovs_topology(
            "  - {name: s1, switch_type: ovs, controller: \"remote,ip=10.9.9.9,port=6633\"}
  - {name: s2, switch_type: ovs, controller: \"tcp:10.8.8.8:6653\"}
  - {name: s3, switch_type: ovs, controller: none}
  - {name: s4, switch_type: ovs}
",
        )
        .unwrap();
        let default = ControllerSpec::parse("remote,ip=127.0.0.1").unwrap();
        let targets: Vec<_> = topology
            .switches()
            .iter()
            .map(|s| s.controller_target(&default).unwrap())
            .collect();
        assert_eq!(
            targets.iter().map(Option::as_deref).collect::<Vec<_>>(),
            [
                Some("tcp:10.9.9.9:6633"),
                Some("tcp:10.8.8.8:6653"),
                None,
                Some("tcp:127.0.0.1:6653")
            ]
        );
        for controller in ["bogus", "cmd=ryu"] {
            let switches =
                format!("  - {{name: s1, switch_type: ovs, controller: \"{controller}\"}}\n");
            assert!(ovs_topology(&switches).is_err(), "{controller}");
        }
    }

    #[test]
    fn controllers_on_linux_bridges_are_reported() {
        let bridge = "  - {name: s1, switch_type: bridge, controller: \"tcp:10.0.0.9:6653\"}\n";
        assert!(ovs_topology(bridge).is_err());

        // Switching the backend keeps the switch's own controller.
        let yaml = format!("nodes:\n  - name: h1\n{bridge}");
        let mut topology = Topology::from_yaml_str(&yaml).unwrap();
        topology.override_switch_type(SwitchType::OpenvSwitch { controller: None });
        let topology = topology.build().unwrap();
        assert_eq!(
            topology.switches()[0].controller(),
            Some("tcp:10.0.0.9:6653")
        );

        let remote = ControllerSpec::parse("remote,ip=127.0.0.1").unwrap();
        let topology = ovs_topology("  - {name: s1, switch_type: bridge}\n").unwrap();
        assert!(topology.warnings().is_empty());
        assert_eq!(topology.with_controller(remote).warnings().len(), 1);
    }

    #[test]
    fn builder_reports_unknown_link_node() {
        let err = Topology::new()
            .add_host("h1", "10.0.0.1", 24)
            .connect("h1", "missing")
            .build()
            .unwrap_err()
            .to_string();
        assert!(err.contains("unknown node 'missing'"), "{err}");
    }

    #[test]
    fn builder_reports_bad_ip_without_panicking() {
        let err = Topology::new()
            .add_host("h1", "not-an-ip", 24)
            .build()
            .unwrap_err()
            .to_string();
        assert!(err.contains("invalid IP"), "{err}");
    }

    #[test]
    fn duplicate_ip_is_rejected() {
        let err = Topology::new()
            .add_host("h1", "10.0.0.1", 24)
            .add_host("h2", "10.0.0.1", 24)
            .build()
            .unwrap_err()
            .to_string();
        assert!(err.contains("duplicate IP"), "{err}");
    }

    #[test]
    fn cidr_address_overrides_subnet_mask_argument() {
        let topo = Topology::new()
            .add_host("h1", "192.0.2.10/30", 8)
            .build()
            .unwrap();
        let host = &topo.hosts()[0];
        assert_eq!(host.ip(), Some("192.0.2.10".parse().unwrap()));
        assert_eq!(host.subnet_mask(), 30);
    }

    #[test]
    fn switch_names_must_fit_interface_limit() {
        let err = Topology::new()
            .add_host("h1", "10.0.0.1", 24)
            .add_switch("a-very-long-switch-name", SwitchType::LinuxBridge)
            .build()
            .unwrap_err()
            .to_string();
        assert!(err.contains("15-character"), "{err}");
    }

    #[test]
    fn duration_parser_accepts_common_units() {
        assert_eq!(parse_duration("5ms").unwrap(), Duration::from_millis(5));
        assert_eq!(parse_duration("1s").unwrap(), Duration::from_secs(1));
        assert_eq!(parse_duration("250us").unwrap(), Duration::from_micros(250));
        assert_eq!(parse_duration("2").unwrap(), Duration::from_millis(2));
    }

    #[test]
    fn long_host_interface_names_are_rejected_at_build_time() {
        let err = Topology::new()
            .add_host("a-really-long-host-name", "10.0.0.1", 24)
            .add_switch("s1", SwitchType::LinuxBridge)
            .connect("a-really-long-host-name", "s1")
            .build()
            .unwrap_err()
            .to_string();
        assert!(err.contains("15-character"), "{err}");
    }

    #[test]
    fn reorder_requires_delay() {
        let err = Topology::new()
            .add_host("h1", "10.0.0.1", 24)
            .add_host("h2", "10.0.0.2", 24)
            .connect_with_params(
                "h1",
                "h2",
                LinkParams {
                    reorder: Some(1.0),
                    ..LinkParams::default()
                },
            )
            .build()
            .unwrap_err()
            .to_string();
        assert!(err.contains("reorder requires delay"), "{err}");
    }

    #[test]
    fn invalid_link_params_from_builder_are_rejected() {
        let err = Topology::new()
            .add_host("h1", "10.0.0.1", 24)
            .add_host("h2", "10.0.0.2", 24)
            .connect_with_params(
                "h1",
                "h2",
                LinkParams {
                    loss: Some(150.0),
                    ..LinkParams::default()
                },
            )
            .build()
            .unwrap_err()
            .to_string();
        assert!(err.contains("loss must be between 0 and 100"), "{err}");
    }

    #[test]
    fn point_to_point_ipbase_allocates_both_addresses() {
        let topo = Topology::new()
            .with_ipbase("192.0.2.0/31")
            .add_host_auto("h1", 31)
            .add_host_auto("h2", 31)
            .build()
            .unwrap();
        let ips: Vec<_> = topo.hosts().iter().filter_map(HostConfig::ip).collect();
        assert_eq!(
            ips,
            vec![
                "192.0.2.0".parse::<IpAddr>().unwrap(),
                "192.0.2.1".parse::<IpAddr>().unwrap()
            ]
        );
    }

    #[test]
    fn point_to_point_ipbase_rejects_extra_hosts() {
        let err = Topology::new()
            .with_ipbase("192.0.2.0/31")
            .add_host_auto("h1", 31)
            .add_host_auto("h2", 31)
            .add_host_auto("h3", 31)
            .build()
            .unwrap_err()
            .to_string();
        assert!(err.contains("does not contain enough addresses"), "{err}");
    }

    #[test]
    fn yaml_extensions_parse_ipv6_gateway_and_mac() {
        let yaml = r#"
name: ext
ipbase: 10.2.0.0/16
ipbase6: fd00:2::/64
arp: true
nodes:
  - name: h1
    ip: 10.2.0.1
    ipv6: fd00:2::10
    gateway: 10.2.0.254
    mac: 00:11:22:33:44:55
  - name: h2
    subnet_mask: 24
links:
  - node_a: h1
    node_b: h2
"#;
        let topo = Topology::from_yaml_str(yaml).unwrap().build().unwrap();
        assert!(topo.static_arp());
        let h1 = &topo.hosts()[0];
        assert_eq!(h1.gateway(), Some("10.2.0.254".parse().unwrap()));
        assert_eq!(h1.mac(), Some([0, 0x11, 0x22, 0x33, 0x44, 0x55]));
        assert_eq!(h1.ipv6(), Some("fd00:2::10".parse().unwrap()));
        assert_eq!(h1.subnet_mask6(), 64);
        let h2 = &topo.hosts()[1];
        assert_eq!(h2.ip(), Some("10.2.0.2".parse().unwrap()));
        assert_eq!(h2.subnet_mask(), 24);
        assert_eq!(h2.ipv6(), Some("fd00:2::1".parse().unwrap()));
    }

    #[test]
    fn prefix_len_override_applies_to_hosts() {
        let topo = Topology::new()
            .add_host("h1", "10.0.0.1", 8)
            .with_prefix_len(24)
            .build()
            .unwrap();
        assert_eq!(topo.hosts()[0].subnet_mask(), 24);
    }

    #[test]
    fn parse_link_params_accepts_prefixed_spec() {
        let params = parse_link_params(
            "tc,bw=10,delay=5ms,jitter=1ms,loss=1,corrupt=0.1,reorder=2,max_queue_size=50",
        )
        .unwrap();
        assert_eq!(params.bandwidth_kbps, Some(10_000));
        assert_eq!(params.delay, Some(Duration::from_millis(5)));
        assert_eq!(params.jitter, Some(Duration::from_millis(1)));
        assert_eq!(params.loss, Some(1.0));
        assert_eq!(params.corrupt, Some(0.1));
        assert_eq!(params.reorder, Some(2.0));
        assert_eq!(params.max_queue_size, Some(50));
        assert!(parse_link_params("reorder=1").is_err());
        assert!(parse_link_params("bw=0").is_err());
        assert!(parse_link_params("max_queue_size=0").is_err());
    }

    #[test]
    fn parse_link_params_directional_overrides_reverse_fields() {
        let (forward, reverse) =
            parse_link_params_directional("bw=10,delay=5ms,loss=1,rev_delay=25ms,rev_bw=2")
                .unwrap();
        assert_eq!(forward.bandwidth_kbps, Some(10_000));
        assert_eq!(forward.delay, Some(Duration::from_millis(5)));
        assert_eq!(forward.loss, Some(1.0));
        let reverse = reverse.expect("reverse parameters present");
        assert_eq!(reverse.bandwidth_kbps, Some(2_000));
        assert_eq!(reverse.delay, Some(Duration::from_millis(25)));
        assert_eq!(reverse.loss, Some(1.0), "unspecified fields are inherited");
    }

    #[test]
    fn yaml_reverse_link_overrides_symmetric_shaping() {
        let yaml = r#"
name: directional
nodes:
  - name: h1
    ip: 10.3.0.1
  - name: h2
    ip: 10.3.0.2
links:
  - node_a: h1
    node_b: h2
    bw: 10
    delay: 5ms
    reverse:
      bw: 2
      delay: 25ms
"#;
        let topo = Topology::from_yaml_str(yaml).unwrap().build().unwrap();
        let link = &topo.links()[0];
        assert_eq!(link.params_for("h1").unwrap().bandwidth_kbps, Some(10_000));
        assert_eq!(
            link.params_for("h1").unwrap().delay,
            Some(Duration::from_millis(5))
        );
        assert_eq!(link.params_for("h2").unwrap().bandwidth_kbps, Some(2_000));
        assert_eq!(
            link.params_for("h2").unwrap().delay,
            Some(Duration::from_millis(25))
        );
    }

    #[test]
    fn yaml_parses_router_forwarding_and_ovs_vlan() {
        let yaml = r#"
name: router-vlan
nodes:
  - name: r1
    ip: 10.9.0.1
    forwarding: true
  - name: s1
    switch_type: OpenvSwitch
links:
  - node_a: r1
    node_b: s1
    vlan: 10
    vlan_trunks: [10, 20]
"#;
        let topo = Topology::from_yaml_str(yaml).unwrap().build().unwrap();
        assert!(topo.hosts()[0].forwarding());
        let link = &topo.links()[0];
        assert_eq!(link.vlan_tag(), Some(10));
        assert_eq!(link.vlan_trunks(), &[10, 20]);
    }

    #[test]
    fn yaml_parses_host_cpu_limit() {
        let yaml = "nodes:\n  - name: h1\n    ip: 10.9.0.1\n    cpu: 0.5\n  - name: h2\n";
        let topo = Topology::from_yaml_str(yaml).unwrap().build().unwrap();
        assert_eq!(topo.hosts()[0].cpu(), Some(0.5));
        assert_eq!(topo.hosts()[0].to_string(), "h1 10.9.0.1/8 (cpu 0.5)");
        assert_eq!(topo.hosts()[1].cpu(), None);
    }

    #[test]
    fn rejects_invalid_host_cpu_limits() {
        for cpu in [0.0, -1.0, 0.001, 1e9, f64::NAN, f64::INFINITY] {
            let mut topo = Topology::new().add_host("h1", "10.9.0.1", 24);
            assert!(topo.set_host_cpu("h1", cpu));
            let error = topo.build().unwrap_err().to_string();
            assert!(error.contains("invalid cpu limit"), "{cpu}: {error}");
        }
    }

    #[test]
    fn yaml_rejects_unknown_and_misplaced_fields() {
        let base = "nodes:\n  - {name: h1, NODE}\n  - {name: s1, type: Switch, SWITCH}\n\
                    links:\n  - {a: h1, b: s1, LINK}\n";
        let load = |node: &str, switch: &str, link: &str, top: &str| {
            let yaml = base
                .replace("NODE", node)
                .replace("SWITCH", switch)
                .replace("LINK", link);
            Topology::from_yaml_str(&format!("{yaml}{top}"))
                .and_then(Topology::build)
                .map_err(|error| error.to_string())
        };
        let (node, switch, link) = ("cpu: 1", "switch_type: ovs", "bw: 1");
        load(node, switch, link, "arp: true\n").unwrap();

        for (result, expected) in [
            (load("cpus: 1", switch, link, ""), "`cpus`"),
            (load(node, "switchtype: ovs", link, ""), "`switchtype`"),
            (load(node, switch, "dealy: 5ms", ""), "`dealy`"),
            (load(node, switch, "reverse: {bwidth: 1}", ""), "`bwidth`"),
            (load(node, switch, link, "ipbse: 10.0.0.0/8\n"), "`ipbse`"),
            (
                load("dpid: 1", switch, link, ""),
                "node 'h1': 'dpid' only applies to switches",
            ),
            (
                load(node, "cpu: 1", link, ""),
                "node 's1': 'cpu' only applies to hosts",
            ),
        ] {
            let error = result.unwrap_err();
            assert!(error.contains(expected), "{expected}: {error}");
        }
    }

    #[test]
    fn yaml_accepts_dup_as_duplicate() {
        let yaml = "nodes: [{name: h1}, {name: h2}]\n\
                    links: [{a: h1, b: h2, dup: 5, reverse: {dup: 7}}]\n";
        let topo = Topology::from_yaml_str(yaml).unwrap().build().unwrap();
        let duplicate = |node| topo.links()[0].params_for(node).unwrap().duplicate;
        assert_eq!(duplicate("h1"), Some(5.0));
        assert_eq!(duplicate("h2"), Some(7.0));
    }

    /// The schema must accept the same fields as the parser.
    #[test]
    fn schema_fields_match_the_parser() {
        let schema: serde_json::Value =
            serde_json::from_str(include_str!("../../../schema/nanonet-topology.schema.json"))
                .unwrap();
        let known = |error: String| -> std::collections::BTreeSet<String> {
            let (_, fields) = error.split_once("expected one of ").expect(&error);
            fields
                .split('`')
                .skip(1)
                .step_by(2)
                .map(str::to_string)
                .collect()
        };
        fn error_of<T: serde::de::DeserializeOwned>() -> String {
            let result = serde_yaml_ng::from_str::<T>("{unknown-field: 1}");
            result.err().unwrap().to_string()
        }
        for (object, parsed) in [
            (&schema, error_of::<FileTopology>()),
            (&schema["$defs"]["node"], error_of::<FileNode>()),
            (&schema["$defs"]["link"], error_of::<FileLink>()),
            (
                &schema["$defs"]["link_params"],
                error_of::<FileLinkParams>(),
            ),
        ] {
            let fields = object["properties"].as_object().unwrap();
            assert_eq!(known(parsed), fields.keys().cloned().collect());
            assert_eq!(object["additionalProperties"], false);
        }
    }

    #[test]
    fn yaml_rejects_out_of_range_vlan() {
        let yaml = r#"
nodes:
  - name: h1
    ip: 10.9.0.1
  - name: s1
    switch_type: OpenvSwitch
links:
  - node_a: h1
    node_b: s1
    vlan: 5000
"#;
        let error = Topology::from_yaml_str(yaml)
            .unwrap()
            .build()
            .unwrap_err()
            .to_string();
        assert!(error.contains("vlan tag"), "{error}");
    }

    #[test]
    fn build_rejects_vlan_on_unsupported_links() {
        for (a, b, expected) in [
            ("s1", "s2", "between a host and a switch"),
            ("h1", "h2", "on one end"),
            ("h1", "br1", "switch_type: OpenvSwitch"),
            ("br1", "h1", "switch_type: OpenvSwitch"),
        ] {
            for (tag, trunks) in [(Some(10), &[][..]), (None, &[10, 20][..])] {
                let mut topology = Topology::new()
                    .add_host("h1", "10.9.0.1", 24)
                    .add_host("h2", "10.9.0.2", 24)
                    .add_switch("s1", SwitchType::OpenvSwitch { controller: None })
                    .add_switch("s2", SwitchType::OpenvSwitch { controller: None })
                    .add_switch("br1", SwitchType::LinuxBridge)
                    .connect(a, b);
                assert!(topology.set_link_vlan(a, b, tag, trunks));
                let error = topology.build().unwrap_err().to_string();
                assert!(error.contains(expected), "{a} <-> {b}: {error}");
            }
        }
    }

    #[test]
    fn nat_adds_gateway_host_and_default_routes() {
        let topo = Topology::new()
            .with_ipbase("10.44.0.0/24")
            .add_host("h1", "10.44.0.1", 24)
            .add_host("h2", "10.44.0.2", 24)
            .add_switch("s1", SwitchType::LinuxBridge)
            .connect("h1", "s1")
            .connect("h2", "s1")
            .with_nat(true)
            .build()
            .unwrap();
        assert!(topo.nat());
        let nat_ip = topo.nat_ip().unwrap();
        assert_eq!(nat_ip, "10.44.0.3".parse::<IpAddr>().unwrap());
        assert_eq!(topo.hosts().len(), 3);
        assert_eq!(topo.hosts()[2].name(), "nat0");
        assert_eq!(topo.hosts()[0].gateway(), Some(nat_ip));
        assert_eq!(topo.hosts()[1].gateway(), Some(nat_ip));
        // build() must be idempotent because Runtime::deploy calls it again.
        let topo = topo.build().unwrap();
        assert_eq!(topo.hosts().len(), 3);
    }

    #[test]
    fn nat_requires_a_switch() {
        let err = Topology::new()
            .add_host("h1", "10.44.0.1", 24)
            .add_host("h2", "10.44.0.2", 24)
            .connect("h1", "h2")
            .with_nat(true)
            .build()
            .unwrap_err()
            .to_string();
        assert!(err.contains("at least one switch"), "{err}");
    }

    #[test]
    fn parse_mac_accepts_colon_and_dash() {
        assert_eq!(
            parse_mac("00:11:22:33:44:55").unwrap(),
            [0, 17, 34, 51, 68, 85]
        );
        assert_eq!(
            parse_mac("00-11-22-33-44-55").unwrap(),
            [0, 17, 34, 51, 68, 85]
        );
        assert!(parse_mac("nope").is_err());
    }
}
