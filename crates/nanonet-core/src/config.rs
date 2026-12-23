use std::net::IpAddr;
use std::time::Duration;

/// Controller configuration for an SDN topology.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ControllerSpec {
    /// Standalone learning switch behaviour with no external controller.
    #[default]
    Standalone,
    /// Explicitly disable controller configuration.
    None,
    /// Connect switches to a remote OpenFlow controller target.
    Remote { target: String },
    /// Spawn an external controller command and connect switches to it.
    Process { command: String, target: String },
}

impl ControllerSpec {
    pub fn parse(spec: &str) -> std::result::Result<Self, String> {
        let spec = spec.trim();
        if spec.is_empty()
            || matches!(
                spec.to_ascii_lowercase().as_str(),
                "default" | "standalone" | "ovsc" | "ovs" | "learning"
            )
        {
            return Ok(Self::Standalone);
        }
        if matches!(spec.to_ascii_lowercase().as_str(), "none" | "null") {
            return Ok(Self::None);
        }
        let parts: Vec<&str> = spec.split(',').map(str::trim).collect();
        let mut target: Option<String> = None;
        let mut ip: Option<String> = None;
        let mut port: Option<String> = None;
        let mut command: Option<String> = None;
        if let Some(first) = parts.first()
            && !first.contains('=')
            && matches!(
                first.to_ascii_lowercase().as_str(),
                "remote" | "cmd" | "process" | "controller"
            )
        {
            // Skip the class name.
        } else if let Some(first) = parts.first()
            && !first.contains('=')
            && (first.contains(':') || first.starts_with("tcp"))
        {
            target = Some((*first).to_string());
        }
        for part in parts {
            let Some((key, value)) = part.split_once('=') else {
                continue;
            };
            let key = key.trim().to_ascii_lowercase();
            let value = value.trim().to_string();
            match key.as_str() {
                "target" => target = Some(value),
                "ip" | "address" | "host" => ip = Some(value),
                "port" => port = Some(value),
                "cmd" | "command" => command = Some(value),
                other => {
                    return Err(format!(
                        "unknown controller option '{other}' (use ip, port, target or command)"
                    ));
                }
            }
        }
        let tcp_target = |ip: Option<String>, port: Option<String>| -> String {
            format!(
                "tcp:{}:{}",
                ip.unwrap_or_else(|| "127.0.0.1".to_string()),
                port.unwrap_or_else(|| "6653".to_string())
            )
        };
        if let Some(command) = command {
            let target = target.unwrap_or_else(|| tcp_target(ip, port));
            return Ok(Self::Process { command, target });
        }
        if let Some(target) = target {
            return Ok(Self::Remote { target });
        }
        if ip.is_some() || port.is_some() {
            return Ok(Self::Remote {
                target: tcp_target(ip, port),
            });
        }
        Err(format!(
            "invalid controller specification '{spec}' (use none, default, remote,ip=...,port=... or cmd=...)"
        ))
    }

    pub fn target(&self) -> Option<&str> {
        match self {
            Self::Remote { target } | Self::Process { target, .. } => Some(target),
            Self::Standalone | Self::None => None,
        }
    }

    pub fn command(&self) -> Option<&str> {
        match self {
            Self::Process { command, .. } => Some(command),
            _ => None,
        }
    }
}

/// MAC address allocation policy for deployed interfaces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MacPolicy {
    /// Deterministic hash of node name and port (the original nanonet scheme).
    #[default]
    Hashed,
    /// Sequential locally-administered addresses (`--mac`).
    Sequential,
}

/// Configuration for a host node.
///
/// A host is a persistent Linux network namespace. The IP address is applied
/// to its first interface once links have been deployed.
#[derive(Clone, Debug)]
pub struct HostConfig {
    name: String,
    ip: Option<IpAddr>,
    subnet_mask: u8,
    ipv6: Option<IpAddr>,
    subnet_mask6: u8,
    gateway: Option<IpAddr>,
    mac: Option<[u8; 6]>,
    forwarding: bool,
    cpu: Option<f64>,
}

impl HostConfig {
    pub fn new(name: &str, ip: Option<IpAddr>, subnet_mask: u8) -> Self {
        Self {
            name: name.to_string(),
            ip,
            subnet_mask,
            ipv6: None,
            subnet_mask6: 64,
            gateway: None,
            mac: None,
            forwarding: false,
            cpu: None,
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn ip(&self) -> Option<IpAddr> {
        self.ip
    }

    pub fn set_ip(&mut self, ip: IpAddr) {
        self.ip = Some(ip);
    }

    pub fn subnet_mask(&self) -> u8 {
        self.subnet_mask
    }

    pub fn set_subnet_mask(&mut self, subnet_mask: u8) {
        self.subnet_mask = subnet_mask;
    }

    pub fn ipv6(&self) -> Option<IpAddr> {
        self.ipv6
    }

    pub fn set_ipv6(&mut self, ipv6: IpAddr) {
        self.ipv6 = Some(ipv6);
    }

    pub fn subnet_mask6(&self) -> u8 {
        self.subnet_mask6
    }

    pub fn set_subnet_mask6(&mut self, subnet_mask6: u8) {
        self.subnet_mask6 = subnet_mask6;
    }

    pub fn gateway(&self) -> Option<IpAddr> {
        self.gateway
    }

    pub fn set_gateway(&mut self, gateway: IpAddr) {
        self.gateway = Some(gateway);
    }

    pub fn mac(&self) -> Option<[u8; 6]> {
        self.mac
    }

    pub fn set_mac(&mut self, mac: [u8; 6]) {
        self.mac = Some(mac);
    }

    /// Whether IPv4/IPv6 forwarding is enabled inside the host namespace.
    pub fn forwarding(&self) -> bool {
        self.forwarding
    }

    pub fn set_forwarding(&mut self, forwarding: bool) {
        self.forwarding = forwarding;
    }

    /// CPU limit in CPUs (`0.5` is half of one CPU), or `None` if unlimited.
    pub fn cpu(&self) -> Option<f64> {
        self.cpu
    }

    pub fn set_cpu(&mut self, cpu: f64) {
        self.cpu = Some(cpu);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SwitchType {
    LinuxBridge,
    OpenvSwitch { controller: Option<String> },
}

#[derive(Clone, Debug)]
pub struct SwitchConfig {
    name: String,
    switch_type: SwitchType,
    controller: Option<String>,
    dpid: Option<u64>,
}

impl SwitchConfig {
    pub fn new(name: &str, switch_type: SwitchType) -> Self {
        Self {
            name: name.to_string(),
            switch_type,
            controller: None,
            dpid: None,
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn switch_type(&self) -> &SwitchType {
        &self.switch_type
    }

    pub fn set_switch_type(&mut self, switch_type: SwitchType) {
        self.switch_type = switch_type;
    }

    /// Controller specification for this switch, if it has its own.
    pub fn controller(&self) -> Option<&str> {
        match &self.switch_type {
            SwitchType::OpenvSwitch {
                controller: Some(controller),
            } => Some(controller),
            _ => self.controller.as_deref(),
        }
    }

    /// Set a controller specification that overrides the topology's. Unlike
    /// the one in [`SwitchType`], it survives a change of switch type.
    pub fn set_controller(&mut self, spec: &str) {
        self.controller = Some(spec.to_string());
    }

    /// OpenFlow datapath ID. `Topology::build` assigns one to every Open
    /// vSwitch switch that has none.
    pub fn dpid(&self) -> Option<u64> {
        self.dpid
    }

    pub fn set_dpid(&mut self, dpid: u64) {
        self.dpid = Some(dpid);
    }

    /// Target this switch connects to: its own controller if it has one,
    /// otherwise the topology's.
    pub fn controller_target(
        &self,
        default: &ControllerSpec,
    ) -> std::result::Result<Option<String>, String> {
        let Some(spec) = self.controller() else {
            return Ok(default.target().map(str::to_string));
        };
        match ControllerSpec::parse(spec)? {
            ControllerSpec::Process { .. } => Err(
                "controller commands (cmd=...) are only supported for the whole topology".into(),
            ),
            spec => Ok(spec.target().map(str::to_string)),
        }
    }
}

/// Traffic-control parameters for one link direction.
///
/// A qdisc installed on an endpoint's interface shapes traffic leaving that
/// interface. Parameters therefore describe one direction: `node_a`'s
/// parameters shape `node_a -> node_b`, while `node_b`'s parameters shape
/// `node_b -> node_a`. Delay and jitter are one-way per direction; a
/// symmetric link with `delay: 5ms` yields roughly 10 ms round-trip time.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LinkParams {
    pub bandwidth_kbps: Option<u64>,
    pub delay: Option<Duration>,
    pub jitter: Option<Duration>,
    pub loss: Option<f64>,
    pub corrupt: Option<f64>,
    pub reorder: Option<f64>,
    pub duplicate: Option<f64>,
    pub max_queue_size: Option<u32>,
}

impl LinkParams {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }
}

/// Link configuration with optional asymmetric reverse-direction parameters.
///
/// `params` apply to `node_a -> node_b`. When `reverse_params` is `None`, the
/// same parameters apply to `node_b -> node_a`. When set, `reverse_params`
/// fully describes `node_b -> node_a`.
#[derive(Clone, Debug)]
pub struct LinkConfig {
    node_a: String,
    node_b: String,
    params: LinkParams,
    reverse_params: Option<LinkParams>,
    vlan_tag: Option<u16>,
    vlan_trunks: Vec<u16>,
}

impl LinkConfig {
    pub fn new(node_a: &str, node_b: &str, params: LinkParams) -> Self {
        Self {
            node_a: node_a.to_string(),
            node_b: node_b.to_string(),
            params,
            reverse_params: None,
            vlan_tag: None,
            vlan_trunks: Vec::new(),
        }
    }

    pub fn new_directional(
        node_a: &str,
        node_b: &str,
        params: LinkParams,
        reverse_params: LinkParams,
    ) -> Self {
        Self {
            node_a: node_a.to_string(),
            node_b: node_b.to_string(),
            params,
            reverse_params: Some(reverse_params),
            vlan_tag: None,
            vlan_trunks: Vec::new(),
        }
    }

    pub fn node_a(&self) -> &str {
        &self.node_a
    }

    pub fn node_b(&self) -> &str {
        &self.node_b
    }

    /// Parameters for `node_a -> node_b`.
    pub fn params(&self) -> &LinkParams {
        &self.params
    }

    /// Parameters for `node_b -> node_a`.
    pub fn reverse_params(&self) -> &LinkParams {
        self.reverse_params.as_ref().unwrap_or(&self.params)
    }

    /// Return the shaping parameters for traffic leaving `node`.
    pub fn params_for(&self, node: &str) -> Option<&LinkParams> {
        if node == self.node_a {
            Some(self.params())
        } else if node == self.node_b {
            Some(self.reverse_params())
        } else {
            None
        }
    }

    pub fn is_asymmetric(&self) -> bool {
        self.reverse_params
            .as_ref()
            .is_some_and(|reverse| reverse != &self.params)
    }

    pub fn set_params(&mut self, params: LinkParams) {
        self.params = params;
        self.reverse_params = None;
    }

    pub fn set_directional_params(&mut self, params: LinkParams, reverse_params: LinkParams) {
        self.params = params;
        self.reverse_params = Some(reverse_params);
    }

    pub fn clear_reverse_params(&mut self) {
        self.reverse_params = None;
    }

    /// Optional OVS access VLAN tag for the switch endpoint of this link.
    pub fn vlan_tag(&self) -> Option<u16> {
        self.vlan_tag
    }

    /// Optional OVS trunk VLAN list for the switch endpoint of this link.
    pub fn vlan_trunks(&self) -> &[u16] {
        &self.vlan_trunks
    }

    pub fn set_vlan(&mut self, tag: Option<u16>, trunks: Vec<u16>) {
        self.vlan_tag = tag;
        self.vlan_trunks = trunks;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_controller_specs() {
        assert_eq!(ControllerSpec::parse("none").unwrap(), ControllerSpec::None);
        assert_eq!(
            ControllerSpec::parse("default").unwrap(),
            ControllerSpec::Standalone
        );
        assert_eq!(
            ControllerSpec::parse("remote,ip=127.0.0.1,port=6653").unwrap(),
            ControllerSpec::Remote {
                target: "tcp:127.0.0.1:6653".into()
            }
        );
        assert_eq!(
            ControllerSpec::parse("remote,target=tcp:10.0.0.5:6633").unwrap(),
            ControllerSpec::Remote {
                target: "tcp:10.0.0.5:6633".into()
            }
        );
        assert_eq!(
            ControllerSpec::parse("cmd=/tmp/controller,ip=127.0.0.1,port=6653").unwrap(),
            ControllerSpec::Process {
                command: "/tmp/controller".into(),
                target: "tcp:127.0.0.1:6653".into()
            }
        );
        assert!(ControllerSpec::parse("nonsense").is_err());
        assert!(ControllerSpec::parse("remote,wat=1").is_err());
    }
}
