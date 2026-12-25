//! Run a real server in one host and a client in another.
//!
//! Requires `python3`, `curl` and `bash`.

use std::time::Duration;

use nanonet::Error;
use nanonet::config::SwitchType;
use nanonet::runtime::Runtime;
use nanonet::topology::Topology;

fn main() -> nanonet::Result<()> {
    // Without explicit addresses, hosts get one from `ipbase`.
    let topology = Topology::new()
        .with_name("http-server")
        .with_ipbase("10.30.0.0/24")
        .add_host_auto("server", 24)
        .add_host_auto("client", 24)
        .add_switch("s1", SwitchType::LinuxBridge)
        .connect("server", "s1")
        .connect("client", "s1")
        .build()?;
    let runtime = Runtime::deploy(topology)?;
    let server = runtime.host("server").expect("server is in the topology");
    let client = runtime.host("client").expect("client is in the topology");

    // The server is only reachable from inside this network. Teardown stops
    // any process still running in a host, so early returns are safe.
    let mut process = server.spawn_program("python3", &["-m", "http.server", "8000"])?;
    if !server.wait_listening(8000, Duration::from_secs(5))? {
        return Err(Error::Command("the HTTP server did not start".into()));
    }

    let output =
        client.output_shell("curl -sS -o /dev/null -w '%{http_code}' http://server:8000/")?;
    println!("HTTP status: {}", String::from_utf8_lossy(&output.stdout));

    process.kill()?;
    process.wait()?;
    Ok(())
}
