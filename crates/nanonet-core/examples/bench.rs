//! Measure deployment and teardown time for a single-switch topology.
//!
//! Run inside a privileged user/network namespace:
//! `unshare -Urmn cargo run -p nanonet --example bench -- 50`

use std::time::Instant;

use nanonet::config::SwitchType;
use nanonet::runtime::Runtime;
use nanonet::topology::Topology;

fn main() -> nanonet::Result<()> {
    let hosts: usize = std::env::args()
        .nth(1)
        .and_then(|value| value.parse().ok())
        .unwrap_or(10)
        .clamp(1, 1000);

    let name = format!("bench-{hosts}");
    let mut builder = Topology::new()
        .with_name(&name)
        .with_ipbase("10.99.0.0/16")
        .add_switch("s1", SwitchType::LinuxBridge);
    for index in 0..hosts {
        let name = format!("h{}", index + 1);
        builder = builder.add_host_auto(&name, 16).connect(&name, "s1");
    }
    let topology = builder.build()?;

    let started = Instant::now();
    let runtime = Runtime::deploy(topology)?;
    let deploy = started.elapsed();

    let started = Instant::now();
    drop(runtime);
    let teardown = started.elapsed();

    println!(
        "hosts={hosts} links={} deploy_ms={} teardown_ms={}",
        hosts,
        deploy.as_millis(),
        teardown.as_millis()
    );
    Ok(())
}
