use std::net::{IpAddr, Ipv4Addr};
use std::os::fd::AsRawFd;

use crate::error::{Error, Result};

use super::host::Host;
use super::lab::LabScope;
use super::netlink::Netlink;

const VETH_ROOT: &str = "nat0-root";
const VETH_NAT: &str = "nat0-up";
const UPSTREAM_ROOT_IP: Ipv4Addr = Ipv4Addr::new(169, 254, 0, 1);
const UPSTREAM_NAT_IP: Ipv4Addr = Ipv4Addr::new(169, 254, 0, 2);
const UPSTREAM_PREFIX: u8 = 30;

/// A routed/NAT gateway namespace connected to the first switch and to the
/// root network namespace through a dedicated upstream veth pair.
pub struct NatGateway {
    nat_host: String,
    root_iface: String,
    nat_iface: String,
    route: Option<(IpAddr, u8, IpAddr)>,
    previous_ip_forward: Option<String>,
}

impl NatGateway {
    pub fn setup(nat_host: &Host, topology_network: IpAddr, prefix_len: u8) -> Result<Self> {
        Self::setup_scoped(nat_host, topology_network, prefix_len, None)
    }

    pub fn setup_scoped(
        nat_host: &Host,
        topology_network: IpAddr,
        prefix_len: u8,
        scope: Option<&LabScope>,
    ) -> Result<Self> {
        let root_iface = scope
            .map(|scope| scope.root_name(VETH_ROOT))
            .unwrap_or_else(|| VETH_ROOT.to_string());
        let nat_iface = VETH_NAT.to_string();
        let temp_nat = scope
            .map(|scope| scope.temp_veth_name(0xffff))
            .unwrap_or_else(|| VETH_NAT.to_string());
        let root = Netlink::root()?;
        root.add_veth(&root_iface, &temp_nat)?;
        let root_index = root.require_link_index(&root_iface)?;
        let nat_root_index = root.require_link_index(&temp_nat)?;
        let ns_file = nat_host.namespace().open()?;
        root.move_to_fd(nat_root_index, ns_file.as_raw_fd())?;
        drop(ns_file);

        root.set_mac(root_index, [0x02, 0x00, 0x00, 0x00, 0x00, 0xfe])?;
        root.set_up(root_index, true)?;
        root.add_address(root_index, IpAddr::V4(UPSTREAM_ROOT_IP), UPSTREAM_PREFIX)?;

        let nat_netlink = Netlink::in_namespace(Some(nat_host.namespace()))?;
        let nat_index = nat_netlink.require_link_index(&temp_nat)?;
        if temp_nat != nat_iface {
            nat_netlink.set_name(nat_index, &nat_iface)?;
        }
        let nat_index = nat_netlink.require_link_index(&nat_iface)?;
        nat_netlink.set_mac(nat_index, [0x02, 0x00, 0x00, 0x00, 0x00, 0xfd])?;
        nat_netlink.set_up(nat_index, true)?;
        nat_netlink.add_address(nat_index, IpAddr::V4(UPSTREAM_NAT_IP), UPSTREAM_PREFIX)?;
        nat_netlink.add_default_route(IpAddr::V4(UPSTREAM_ROOT_IP))?;

        let status = nat_host.run_shell("echo 1 > /proc/sys/net/ipv4/ip_forward")?;
        if !status.success() {
            return Err(Error::Command(
                "failed to enable IPv4 forwarding in NAT namespace".into(),
            ));
        }
        configure_masquerade(nat_host);

        // Enable forwarding in the root namespace for traffic arriving from
        // the topology through the NAT gateway. Save the previous value so it
        // can be restored on teardown.
        let previous_ip_forward = std::fs::read_to_string("/proc/sys/net/ipv4/ip_forward").ok();
        std::fs::write("/proc/sys/net/ipv4/ip_forward", "1")?;

        let gateway = IpAddr::V4(UPSTREAM_NAT_IP);
        root.add_route(topology_network, prefix_len, gateway)?;

        Ok(Self {
            nat_host: nat_host.name().to_string(),
            root_iface,
            nat_iface,
            route: Some((topology_network, prefix_len, gateway)),
            previous_ip_forward,
        })
    }

    pub fn nat_host(&self) -> &str {
        &self.nat_host
    }

    pub fn root_iface(&self) -> &str {
        &self.root_iface
    }

    pub fn nat_iface(&self) -> &str {
        &self.nat_iface
    }

    pub fn previous_ip_forward(&self) -> Option<&str> {
        self.previous_ip_forward.as_deref()
    }

    /// Remove the upstream link, route and forwarding setting.
    pub fn cleanup(&mut self) {
        if let Ok(root) = Netlink::root() {
            if let Some((destination, prefix_len, gateway)) = self.route.take() {
                let _ = root.delete_route(destination, prefix_len, gateway);
            }
            let _ = root.delete_link_by_name(&self.root_iface);
        }
        if let Some(previous) = self.previous_ip_forward.take() {
            let _ = std::fs::write("/proc/sys/net/ipv4/ip_forward", previous);
        }
    }
}

impl Drop for NatGateway {
    fn drop(&mut self) {
        self.cleanup();
    }
}

fn configure_masquerade(nat_host: &Host) {
    let command = format!(
        "if command -v iptables >/dev/null 2>&1; then \
             iptables -t nat -C POSTROUTING -o {VETH_NAT} -j MASQUERADE 2>/dev/null || \
             iptables -t nat -A POSTROUTING -o {VETH_NAT} -j MASQUERADE; \
         elif command -v nft >/dev/null 2>&1; then \
             nft add table ip nanonet 2>/dev/null || true; \
             nft 'add chain ip nanonet post {{ type nat hook postrouting priority srcnat; policy accept; }}' 2>/dev/null || true; \
             nft add rule ip nanonet post oifname \"{VETH_NAT}\" masquerade 2>/dev/null || true; \
         fi"
    );
    if let Ok(output) = nat_host.output_shell(&command)
        && !output.status.success()
    {
        tracing::debug!(
            "NAT masquerade helper failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
