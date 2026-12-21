use std::net::IpAddr;
use std::time::Duration;

/// MAC address allocation policy for deployed interfaces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MacPolicy {
    /// Deterministic hash of node name and port (the original nanonet scheme).
    #[default]
    Hashed,
    /// Sequential locally-administered addresses, similar to Mininet's `--mac`.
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
}

impl SwitchConfig {
    pub fn new(name: &str, switch_type: SwitchType) -> Self {
        Self {
            name: name.to_string(),
            switch_type,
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
}

/// Parameters applied to both ends of a virtual link.
///
/// Traffic-control parameters are parsed and validated here; applying them is
/// handled by the runtime traffic-control layer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LinkParams {
    pub bandwidth_kbps: Option<u64>,
    pub delay: Option<Duration>,
    pub jitter: Option<Duration>,
    pub loss: Option<f64>,
    pub corrupt: Option<f64>,
    pub reorder: Option<f64>,
}

impl LinkParams {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }
}

#[derive(Clone, Debug)]
pub struct LinkConfig {
    node_a: String,
    node_b: String,
    params: LinkParams,
}

impl LinkConfig {
    pub fn new(node_a: &str, node_b: &str, params: LinkParams) -> Self {
        Self {
            node_a: node_a.to_string(),
            node_b: node_b.to_string(),
            params,
        }
    }

    pub fn node_a(&self) -> &str {
        &self.node_a
    }

    pub fn node_b(&self) -> &str {
        &self.node_b
    }

    pub fn params(&self) -> &LinkParams {
        &self.params
    }

    pub fn set_params(&mut self, params: LinkParams) {
        self.params = params;
    }
}
