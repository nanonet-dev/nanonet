# Rust library

The `nanonet` crate builds networks from Rust code. Use it to test a program on a
real network, or when an experiment needs more logic than a
[scenario file](experiments.md) allows.

This guide goes through the main tasks. The full API is on
[docs.rs](https://docs.rs/nanonet), and [`examples/rust/`](../examples/rust) has
complete programs.

## First program

```bash
cargo add nanonet
```

```rust
use nanonet::config::SwitchType;
use nanonet::runtime::Runtime;
use nanonet::topology::Topology;

fn main() -> nanonet::Result<()> {
    // Describe the network. Nothing is created yet.
    let topology = Topology::new()
        .with_name("demo")
        .add_host("h1", "10.10.0.1", 24)
        .add_host("h2", "10.10.0.2", 24)
        .add_switch("s1", SwitchType::LinuxBridge)
        .connect("h1", "s1")
        .connect("h2", "s1")
        .build()?;

    // Create it on this machine.
    let runtime = Runtime::deploy(topology)?;

    let result = runtime.ping_all(2); // timeout in seconds
    println!("{}/{} pairs reachable", result.passed, result.total);
    Ok(())
    // Dropping `runtime` removes the network.
}
```

Deploying needs root. Build as your user and run the program with `sudo`:

```bash
cargo build
sudo target/debug/<your-program>
```

It also works [without root](#run-without-root).

The two types to know are:

- **`Topology`**, a description. It needs no privileges and changes nothing.
- **`Runtime`**, the deployed network. It gives you hosts, switches and links to work
  with.

The snippets below assume a deployed `runtime` with hosts `h1` and `h2` on a switch
`s1`.

## Describe a network

### Hosts and switches

```rust
let topology = Topology::new()
    .with_ipbase("10.30.0.0/24")
    .add_host("server", "10.30.0.1", 24)
    .add_host_auto("client", 24) // next free address in `ipbase`
    .add_switch("s1", SwitchType::LinuxBridge)
    .connect("server", "s1")
    .connect("client", "s1")
    .build()?;
```

The builder does not stop at a mistake such as an invalid address. `build()`
reports them.

For Open vSwitch, use `SwitchType::OpenvSwitch { controller: None }`.

### Links with limits

`LinkParams` holds bandwidth, delay, loss and the other link conditions. Anything
left out is unlimited:

```rust
let slow = LinkParams {
    bandwidth_kbps: Some(10_000), // 10 Mbps
    delay: Some(Duration::from_millis(5)),
    loss: Some(0.5), // percent
    ..LinkParams::default()
};
let topology = Topology::new()
    .add_host("h1", "10.10.0.1", 24)
    .add_host("h2", "10.10.0.2", 24)
    .connect_with_params("h1", "h2", slow)
    .build()?;
```

They apply in each direction, so 5 ms of delay adds 10 ms to the round trip. Use
`connect_directional` for different values each way. See
[Link shaping](measurement.md).

### Options on existing nodes

The `set_*` methods change a host, switch or link that is already in the topology.
They are not chained, and return `false` if it does not exist:

```rust
let mut topology = Topology::new()
    .add_host("h1", "10.1.0.2", 24)
    .add_host("r1", "10.1.0.1", 24)
    .connect("h1", "r1");
assert!(topology.set_host_gateway("h1", "10.1.0.1".parse().unwrap()));
assert!(topology.set_host_forwarding("r1", true));
let topology = topology.build()?;
```

| To set | Method |
|---|---|
| Default gateway, routing | `set_host_gateway`, `set_host_forwarding` |
| IPv6 and MAC address | `set_host_ipv6`, `set_host_mac` |
| CPU limit | `set_host_cpu` |
| VLANs of a host's switch port | `set_link_vlan` |
| OpenFlow controller and datapath ID | `set_switch_controller`, `set_switch_dpid` |

Options for the whole network are chained like the nodes: `with_nat`,
`with_static_arp`, `with_mac_policy`, `with_ipbase6` and `with_controller`.

### From YAML or a template

```rust
let from_file = Topology::from_yaml("topology.yaml")?;
let from_text = Topology::from_yaml_str("nodes: [{ name: h1 }]")?;
let tree = Topology::from_template("tree,2,2", SwitchType::LinuxBridge)?;
```

See the [YAML reference](yaml-reference.md) and the list of
[templates](cli.md#templates). You can change the result with the methods above
before deploying it.

## Run commands in hosts

`runtime.host(name)` returns a `Host`. Its commands run on your machine, but see
only that host's network:

```rust
let h1 = runtime.host("h1").expect("h1 is in the topology");

h1.run_shell("ip addr")?; // prints to the terminal
let output = h1.output_shell("ping -c 1 h2")?; // captures the output
println!("{}", String::from_utf8_lossy(&output.stdout));
```

`Ok` means that the command ran, not that it succeeded: check `status.success()`.

| Method | Waits | Output |
|---|---|---|
| `run_shell`, `run_program` | Yes | Terminal |
| `output_shell` | Yes | Returned |
| `spawn_shell`, `spawn_program` | No | Terminal |
| `spawn_shell_to_file` | No | File |

The `_shell` methods take a command line for `/bin/sh`. The `_program` ones take a
program and its arguments, so nothing needs quoting.

### Start a server and connect to it

```rust
let h1 = runtime.host("h1").expect("h1 is in the topology");
let h2 = runtime.host("h2").expect("h2 is in the topology");

let mut server = h1.spawn_program("python3", &["-m", "http.server", "8000"])?;
if h1.wait_listening(8000, Duration::from_secs(5))? {
    h2.run_shell("curl -sI http://h1:8000/")?;
}
server.kill()?;
server.wait()?;
```

`wait_listening` waits until a TCP port accepts connections. It needs `bash`. Removing
the network also kills processes still running in its hosts.

## Change the network while it runs

```rust
let slow = LinkParams {
    delay: Some(Duration::from_millis(50)),
    ..LinkParams::default()
};
runtime.set_link_params("h1", "s1", &slow)?;
runtime.set_link_params("h1", "s1", &LinkParams::default())?; // no limits

runtime.set_link_state("h1", "s1", false)?; // disconnect
runtime.set_link_state("h1", "s1", true)?;
```

Each call replaces all the link's parameters; those left out are removed.
`set_link_params_directional` takes separate values for each direction.

## Measure

```rust
let ping = runtime.ping_stats("h1", "h2", 10, 1)?; // 10 pings, 1 s timeout
println!("loss {}%, average {:?} ms", ping.loss_percent, ping.rtt_avg_ms);

let tcp = runtime.iperf_pair("h1", "h2", 5)?; // 5 seconds
println!("{:?} Mbps", tcp.mbps);

for link in runtime.stats()?.links {
    println!("{}: {} bytes sent", link.iface, link.counters.tx_bytes);
}
```

- An unreachable host is a result, not an error: `ping_pair` returns `false`, and
  `ping_stats` reports 100% loss.
- `iperf_pair` needs `iperf` or `iperf3`. `iperf_udp_pair` tests UDP.
- `runtime.collect_artifacts(dir)` saves the topology, counters and host diagnostics
  as [files](experiments.md#artifacts).

## Run a scenario

[Scenario files](experiments.md) also work from Rust:

```rust
use nanonet::experiment::{Scenario, run_scenario};

let scenario = Scenario::from_yaml("scenario.yaml")?;
let report = run_scenario(&runtime, &scenario, || false)?;
for check in &report.results {
    println!("{}: {}", check.name, check.passed);
}
```

The last argument is a function that nanonet calls while it waits. Return `true` to
stop early.

## Use Open vSwitch

`runtime.switch(name)` returns a `Switch`. With Open vSwitch, it can change OpenFlow
flows:

```rust
let s1 = runtime.switch("s1").expect("s1 is in the topology");
s1.del_flows(None)?; // all of them
s1.add_flow("priority=10,in_port=1,actions=output:2")?;
s1.add_flow("priority=10,in_port=2,actions=output:1")?;
for flow in s1.dump_flows()? {
    println!("{flow}");
}
```

This needs the `ovs-ofctl` tool. See [OpenFlow flows](cli.md#openflow-flows) for port
numbers and the default flow.

To use an OpenFlow controller, set it in the topology and wait for the switches to
connect:

```rust
let topology = Topology::new()
    .add_host("h1", "10.10.0.1", 24)
    .add_switch("s1", SwitchType::OpenvSwitch { controller: None })
    .connect("h1", "s1")
    .with_controller(ControllerSpec::Remote {
        target: "tcp:127.0.0.1:6653".into(),
    })
    .build()?;
let runtime = Runtime::deploy(topology)?;

let missing = runtime.wait_for_controllers(Duration::from_secs(12))?;
assert!(missing.is_empty(), "not connected: {missing:?}");
```

`nanonet::runtime::ovs` gives lower-level access to Open vSwitch.

## Use it in tests

A test can deploy its own network:

```rust
#[test]
fn hosts_reach_each_other() -> nanonet::Result<()> {
    let topology = Topology::from_template("single,2", SwitchType::LinuxBridge)?;
    let runtime = Runtime::deploy(topology)?;
    assert!(runtime.ping_pair("h1", "h2", 2)?);
    Ok(())
}
```

Several networks can exist at once, even with the same host names, so tests can run in
parallel. If they measure delay or bandwidth, run them one at a time with
`cargo test -- --test-threads=1`.

### Run without root

Where unprivileged user namespaces are enabled, run any program or test in one:

```bash
mkdir -p /tmp/nanonet/netns /tmp/nanonet/run
unshare -Urmn env \
  NANONET_NETNS_DIR=/tmp/nanonet/netns \
  NANONET_RUN_DIR=/tmp/nanonet/run \
  cargo test
```

The [rootless mode](operations.md#rootless-mode) limits apply here too.

## Good to know

- **Cleanup:** the network is removed when `Runtime` is dropped, also after an error
  or a panic that unwinds. It is not if the process is killed, and by default Ctrl-C
  kills it. Handle the signal in your program, or run `sudo nanonet clean` afterwards.
- **Async code:** the library blocks, and panics if called directly from async code
  on Tokio. Use `tokio::task::spawn_blocking` or a separate thread, also for dropping
  the `Runtime`.
- **Errors:** functions return `nanonet::Error`. Deploying without privileges gives
  `Error::NotRoot`, and an invalid topology gives `Error::Topology`.
- **Stability:** nanonet is in beta, and the API can change between releases.
