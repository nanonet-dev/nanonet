use crate::config::LinkParams;

/// The kind of node an interface belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeKind {
    Host,
    Switch,
}

/// A deployed veth link. Both ends are named `<node>-eth<port>`
/// (`h1-eth0`, `s1-eth1`).
#[derive(Clone, Debug)]
pub struct Link {
    pub node_a: String,
    pub node_b: String,
    pub iface_a: String,
    pub iface_b: String,
    pub kind_a: NodeKind,
    pub kind_b: NodeKind,
    pub port_a: u16,
    pub port_b: u16,
    /// Shaping for traffic leaving `node_a` (node_a -> node_b).
    pub params: LinkParams,
    /// Shaping for traffic leaving `node_b` (node_b -> node_a).
    pub reverse_params: LinkParams,
    /// Optional OVS access VLAN tag on the switch endpoint.
    pub vlan_tag: Option<u16>,
    /// Optional OVS trunk VLAN list on the switch endpoint.
    pub vlan_trunks: Vec<u16>,
}

impl Link {
    /// Return the shaping parameters for traffic leaving `node`.
    pub fn params_for(&self, node: &str) -> Option<&LinkParams> {
        if node == self.node_a {
            Some(&self.params)
        } else if node == self.node_b {
            Some(&self.reverse_params)
        } else {
            None
        }
    }
}

impl Link {
    pub fn interface_for(&self, node: &str) -> Option<(&str, NodeKind)> {
        if node == self.node_a {
            Some((self.iface_a.as_str(), self.kind_a))
        } else if node == self.node_b {
            Some((self.iface_b.as_str(), self.kind_b))
        } else {
            None
        }
    }

    pub fn peer_of(&self, node: &str) -> Option<&str> {
        if node == self.node_a {
            Some(&self.node_b)
        } else if node == self.node_b {
            Some(&self.node_a)
        } else {
            None
        }
    }

    pub fn describe(&self) -> String {
        format!(
            "{}:{} <-> {}:{}",
            self.node_a, self.iface_a, self.node_b, self.iface_b
        )
    }
}

/// Linux interface names are limited to IFNAMSIZ - 1 bytes.
pub fn validate_ifname(name: &str) -> crate::error::Result<()> {
    if name.is_empty() || name.len() > 15 {
        return Err(crate::error::Error::Config(format!(
            "interface name '{name}' must be 1-15 characters"
        )));
    }
    Ok(())
}

/// Deterministic, locally administered MAC address for an interface.
pub fn mac_address(node: &str, port: u16) -> [u8; 6] {
    let mut hash = 2_166_136_261u32;
    for byte in node.bytes() {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(16_777_619);
    }
    [
        0x02,
        (hash >> 24) as u8,
        (hash >> 16) as u8,
        (hash >> 8) as u8,
        (port >> 8) as u8,
        port as u8,
    ]
}

/// Sequential MAC addresses for the `--mac` policy.
pub fn sequential_mac(index: u64) -> [u8; 6] {
    [0x00, 0x00, 0x00, 0x00, (index >> 8) as u8, index as u8]
}
