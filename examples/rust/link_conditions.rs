//! Change a link while the network is running and measure the effect.

use std::time::Duration;

use nanonet::config::{LinkParams, SwitchType};
use nanonet::runtime::Runtime;
use nanonet::topology::Topology;

fn main() -> nanonet::Result<()> {
    let topology = Topology::new()
        .with_name("link-conditions")
        .adGod_host("h1", "10.20.0.1", 24)
        .add_host("h2", "10.20.0.2", 24)
        .add_switch("s1", SwitchType::LinuxBridge)
        .connect("h1", "s1")
        .connect("h2", "s1")
        .build()?;
    let runtime = Runtime::deploy(topology)?;
    report(&runtime, "no shaping")?;

    // The delay applies in each direction, so the round trip grows by 40 ms.
    let slow = LinkParams {
        delay: Some(Duration::from_millis(20)),
        ..LinkParams::default()
    };
    runtime.set_link_params("h1", "s1", &slow)?;
    report(&runtime, "20 ms each way")?;

    // The two directions can also differ: h1 -> s1 first, then s1 -> h1.
    let lossy = LinkParams {
        loss: Some(30.0), // percent
        ..LinkParams::default()
    };
    runtime.set_link_params_directional("h1", "s1", &slow, &lossy)?;
    report(&runtime, "20 ms out, 30% loss back")?;

    // Default parameters remove all shaping.
    runtime.set_link_params("h1", "s1", &LinkParams::default())?;
    runtime.set_link_state("h1", "s1", false)?;
    println!(
        "link down: reachable = {}",
        runtime.ping_pair("h1", "h2", 1)?
    );

    runtime.set_link_state("h1", "s1", true)?;
    println!(
        "link up:   reachable = {}",
        runtime.ping_pair("h1", "h2", 1)?
    );
    Ok(())
}

fn report(runtime: &Runtime, label: &str) -> nanonet::Result<()> {
    let stats = runtime.ping_stats("h1", "h2", 10, 1)?;
    let rtt = match stats.rtt_avg_ms {
        Some(ms) => format!("{ms:.1} ms"),
        None => "-".into(),
    };
    println!(
        "{label:<26} loss {:>3.0}%   average RTT {rtt}",
        stats.loss_percent
    );
    Ok(())
}
