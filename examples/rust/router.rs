//! Two subnets joined by a router:
//!
//! ```text
//! h1 (10.1.0.2) --- (10.1.0.1) r1 (10.2.0.1) --- (10.2.0.2) h2
//! ```

use std::net::{IpAddr, Ipv4Addr};

use nanonet::runtime::Runtime;
use nanonet::topology::Topology;

const LEFT_GATEWAY: IpAddr = IpAddr::V4(Ipv4Addr::new(10, 1, 0, 1));
const RIGHT_GATEWAY: IpAddr = IpAddr::V4(Ipv4Addr::new(10, 2, 0, 1));

fn main() -> nanonet::Result<()> {
    // Interfaces are numbered in link order: r1-eth0 faces h1, r1-eth1 faces h2.
    let mut topology = Topology::new()
        .with_name("router")
        .add_host("h1", "10.1.0.2", 24)
        .add_host("h2", "10.2.0.2", 24)
        .add_host("r1", "10.1.0.1", 24)
        .connect("h1", "r1")
        .connect("h2", "r1");
    // These return false if the host does not exist.
    assert!(topology.set_host_gateway("h1", LEFT_GATEWAY));
    assert!(topology.set_host_gateway("h2", RIGHT_GATEWAY));
    assert!(topology.set_host_forwarding("r1", true));

    let runtime = Runtime::deploy(topology.build()?)?;

    // The topology sets the address of r1-eth0; add the one for r1-eth1.
    let r1 = runtime.host("r1").expect("r1 is in the topology");
    r1.add_address_to_interface("r1-eth1", RIGHT_GATEWAY, 24)?;

    let reachable = runtime.ping_pair("h1", "h2", 2)?;
    println!(
        "h1 -> h2 through r1: {}",
        if reachable { "ok" } else { "failed" }
    );
    Ok(())
}
