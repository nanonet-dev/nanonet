use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr};
use std::os::fd::AsRawFd;
use std::path::PathBuf;

use crate::error::{Error, Result};

use super::host::Host;
use super::lab::LabScope;
use super::netlink::Netlink;
use super::state;

const VETH_ROOT: &str = "nat0-root";
const VETH_NAT: &str = "nat0-up";
const UPSTREAM_PREFIX: u8 = 30;
/// Each lab gets its own /30 from 169.254.0.0/17. The other half contains the
/// metadata address of cloud providers, 169.254.169.254.
const UPSTREAM_SUBNETS: u32 = 1 << 13;

/// A routed/NAT gateway namespace connected to the first switch and to the
/// root network namespace through a dedicated upstream veth pair.
pub struct NatGateway {
    nat_host: String,
    root_iface: String,
    nat_iface: String,
    route: Option<(IpAddr, u8, IpAddr)>,
    previous_ip_forward: Option<String>,
    /// Identifies the lab in the state files.
    netns_dir: PathBuf,
}

impl NatGateway {
    pub fn setup(nat_host: &Host, topology_network: IpAddr, prefix_len: u8) -> Result<Self> {
        let _lock = state::lock()?;
        Self::setup_scoped(nat_host, topology_network, prefix_len, None)
    }

    /// The caller holds the state lock until it has saved the lab's state, so
    /// that labs deployed at the same time do not choose the same subnet.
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
        let (root_ip, nat_ip) = free_upstream_subnet(&root.addresses()?)?;
        root.add_veth(&root_iface, &temp_nat)?;
        let root_index = root.require_link_index(&root_iface)?;
        let nat_root_index = root.require_link_index(&temp_nat)?;
        let ns_file = nat_host.namespace().open()?;
        root.move_to_fd(nat_root_index, ns_file.as_raw_fd())?;
        drop(ns_file);

        root.set_mac(root_index, [0x02, 0x00, 0x00, 0x00, 0x00, 0xfe])?;
        root.set_up(root_index, true)?;
        root.add_address(root_index, IpAddr::V4(root_ip), UPSTREAM_PREFIX)?;

        let nat_netlink = Netlink::in_namespace(Some(nat_host.namespace()))?;
        let nat_index = nat_netlink.require_link_index(&temp_nat)?;
        if temp_nat != nat_iface {
            nat_netlink.set_name(nat_index, &nat_iface)?;
        }
        let nat_index = nat_netlink.require_link_index(&nat_iface)?;
        nat_netlink.set_mac(nat_index, [0x02, 0x00, 0x00, 0x00, 0x00, 0xfd])?;
        nat_netlink.set_up(nat_index, true)?;
        nat_netlink.add_address(nat_index, IpAddr::V4(nat_ip), UPSTREAM_PREFIX)?;
        nat_netlink.add_default_route(IpAddr::V4(root_ip))?;

        let status = nat_host.run_shell("echo 1 > /proc/sys/net/ipv4/ip_forward")?;
        if !status.success() {
            return Err(Error::Command(
                "failed to enable IPv4 forwarding in NAT namespace".into(),
            ));
        }
        configure_masquerade(nat_host);

        let gateway = IpAddr::V4(nat_ip);
        root.add_route(topology_network, prefix_len, gateway)
            .map_err(|error| match error {
                Error::Netlink(rtnetlink::Error::NetlinkError(message))
                    if message.raw_code() == -libc::EEXIST =>
                {
                    Error::Config(format!(
                        "this machine already has a route to {topology_network}/{prefix_len}; \
                         labs with NAT need different networks, so set another ipbase"
                    ))
                }
                error => error,
            })?;

        // Enable forwarding in the root namespace for traffic arriving from
        // the topology through the NAT gateway. This is the last step, so a
        // failed setup leaves the setting alone.
        let previous_ip_forward = state::enable_ip_forward()?;

        Ok(Self {
            nat_host: nat_host.name().to_string(),
            root_iface,
            nat_iface,
            route: Some((topology_network, prefix_len, gateway)),
            previous_ip_forward,
            netns_dir: scope
                .map(|scope| scope.netns_dir().to_path_buf())
                .unwrap_or_default(),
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
        if let Some(previous) = self.previous_ip_forward.take()
            && let Err(e) =
                state::release_ip_forward(&self.netns_dir.display().to_string(), &previous)
        {
            tracing::warn!("failed to restore ip_forward: {e}");
        }
    }
}

impl Drop for NatGateway {
    fn drop(&mut self) {
        self.cleanup();
    }
}

/// First /30 without an address in `used`, as the root and NAT ends of the link.
fn free_upstream_subnet(used: &[IpAddr]) -> Result<(Ipv4Addr, Ipv4Addr)> {
    let subnet = |address: Ipv4Addr| u32::from(address) >> (32 - UPSTREAM_PREFIX);
    let used: HashSet<u32> = used
        .iter()
        .filter_map(|address| match address {
            IpAddr::V4(address) => Some(subnet(*address)),
            IpAddr::V6(_) => None,
        })
        .collect();
    let first = subnet(Ipv4Addr::new(169, 254, 0, 0));
    (first..first + UPSTREAM_SUBNETS)
        .find(|subnet| !used.contains(subnet))
        .map(|subnet| {
            let network = subnet << (32 - UPSTREAM_PREFIX);
            (Ipv4Addr::from(network + 1), Ipv4Addr::from(network + 2))
        })
        .ok_or_else(|| Error::Config("no free 169.254.0.0/17 subnet for NAT".into()))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upstream_subnet_skips_used_ones() {
        let free = |used: &[&str]| {
            let used: Vec<IpAddr> = used.iter().map(|ip| ip.parse().unwrap()).collect();
            free_upstream_subnet(&used).unwrap().0.to_string()
        };
        assert_eq!(free(&["10.0.0.1", "fe80::1"]), "169.254.0.1");
        assert_eq!(free(&["169.254.0.1", "169.254.0.6"]), "169.254.0.9");
        assert_eq!(free(&["169.254.0.5"]), "169.254.0.1");
    }
}
