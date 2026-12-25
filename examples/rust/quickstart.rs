//! Two hosts connected through a switch: deploy, test and tear down.

use std::time::Duration;

use nanonet::config::{LinkParams, SwitchType};
use nanonet::runtime::Runtime;
use nanonet::topology::Topology;

fn main() -> nanonet::Result<()> {
    let topology = Topology::new()
        .with_name("quickstart")
        .add_host("h1", "10.10.0.1", 24)
        .add_host("h2", "10.10.0.2", 24)
        .add_switch("s1", SwitchType::LinuxBridge)
        .connect_with_params(
            "h1",
            "s1",
            LinkParams {
                bandwidth_kbps: Some(10_000), // 10 Mbps
                delay: Some(Duration::from_millis(5)),
                ..LinkParams::default()
            },
        )
        .connect("h2", "s1")
        .build()?;

    let runtime = Runtime::deploy(topology)?;

    let summary = runtime.ping_all(2);
    println!("pingall: {}/{} passed", summary.passed, summary.total);

    // Any command can run inside a host. Hosts can reach each other by name.
    let h1 = runtime.host("h1").expect("h1 is in the topology");
    let status = h1.run_shell("ping -c 3 h2")?;
    println!("ping exited with {status}");

    // Dropping `runtime` removes the hosts, switches and links.
    Ok(())
}
