# Rust library guide

The `nanonet` crate defines and controls topologies from Rust code:

```bash
cargo add nanonet
```

Full API documentation is on [docs.rs](https://docs.rs/nanonet), and complete
programs are in [`examples/rust/`](../examples/rust).

## Full example

```rust
use std::time::Duration;

use nanonet::config::{ControllerSpec, LinkParams, MacPolicy, SwitchType};
use nanonet::runtime::Runtime;
use nanonet::topology::Topology;

fn main() -> nanonet::Result<()> {
    let topology = Topology::new()
        .with_name("rust-demo")
        .with_ipbase("10.10.0.0/16")
        .with_mac_policy(MacPolicy::Sequential)
        .with_static_arp(true)
        .add_host("h1", "10.10.0.1", 24)
        .add_host("h2", "10.10.0.2", 24)
        .add_switch("s1", SwitchType::LinuxBridge)
        .connect_with_params(
            "h1",
            "s1",
            LinkParams {
                bandwidth_kbps: Some(10_000),
                delay: Some(Duration::from_millis(5)),
                jitter: Some(Duration::from_millis(1)),
                max_queue_size: Some(100),
                ..LinkParams::default()
            },
        )
        .connect("h2", "s1")
        .build()?;

    let runtime = Runtime::deploy(topology)?;

    let summary = runtime.ping_all(2);
    println!("pingall: {}/{} passed", summary.passed, summary.total);

    runtime
        .host("h1")
        .expect("h1 must exist")
        .run_shell("ping -c 3 10.10.0.2")?;

    // Replace or clear link shaping at runtime.
    runtime.set_link_params(
        "h1",
        "s1",
        &LinkParams {
            delay: Some(Duration::from_millis(50)),
            loss: Some(1.0),
            ..LinkParams::default()
        },
    )?;
    runtime.set_link_params("h1", "s1", &LinkParams::default())?;

    // OVS switches are created through OVSDB; controllers can be remote or spawned.
    let ovs = Topology::new()
        .add_host("h1", "10.30.0.1", 24)
        .add_host("h2", "10.30.0.2", 24)
        .add_switch("s1", SwitchType::OpenvSwitch { controller: None })
        .with_controller(ControllerSpec::Remote {
            target: "tcp:127.0.0.1:6653".into(),
        })
        .connect("h1", "s1")
        .connect("h2", "s1")
        .build()?;
    let ovs_runtime = Runtime::deploy(ovs)?;
    println!("ovs bridges: {}", ovs_runtime.bridges().len());
    drop(ovs_runtime);

    // `runtime` is dropped here and tears everything down automatically.
    Ok(())
}
```

Run it as root, or without root as shown in the
[examples](../examples/rust/README.md#run). The second half needs Open vSwitch.

## Topology builder

`Topology` collects errors, such as a duplicate name, and returns them all from
`build()`.

The `with_*`, `add_*` and `connect*` methods can be chained. The `set_*` and
`override_*` methods change an existing topology instead. The `set_*` ones return
`false` if the node or link does not exist:

```rust,ignore
let mut topology = Topology::new().add_host("r1", "10.0.0.1", 24);
assert!(topology.set_host_forwarding("r1", true));
```

- Addressing/flags: `.with_name()`, `.with_ipbase()`, `.with_ipbase6()`,
  `.with_prefix_len()`, `.with_mac_policy()`, `.with_static_arp()`,
  `.with_controller()`, `.with_nat()`.
- Nodes: `.add_host()`, `.add_host_auto()`, `.add_switch()`,
  `.set_host_gateway()`, `.set_host_mac()`, `.set_host_ipv6()`,
  `.set_host_forwarding()`, `.set_host_cpu()`, `.set_switch_dpid()`,
  `.set_switch_controller()`, `.set_link_vlan()`.
- Links: `.connect()`, `.connect_with_params()`, `.connect_directional()`,
  `.override_switch_type()`, `.override_link_params()`.
- Templates: `.from_template("linear,3,2", SwitchType::LinuxBridge)` or
  `nanonet::topology::templates::TopoSpec::parse(...)`.
- YAML: `Topology::from_yaml(path)`, `Topology::from_yaml_str(contents)`.

## Runtime

`Runtime::deploy(topology)` requires root/`CAP_NET_ADMIN` + `CAP_SYS_ADMIN` and
tears everything down when dropped, or earlier with `.teardown()`. Destructors do
not run if the process is killed, also by Ctrl-C unless you handle it; use
`nanonet clean` to remove what is left.

- Inspect: `.topology()`, `.hosts()`, `.bridges()`, `.controllers()`, `.links()`,
  `.host()`, `.switch()`, `.nat_gateway()`.
- Control: `.set_link_state()`, `.set_link_params()`,
  `.set_link_params_directional()`, `.set_switch_controller()`,
  `.wait_for_controllers(timeout)`.
- Tests/measurements: `.ping_pair()`, `.ping_all()`, `.ping_stats()`,
  `.iperf_pair()`, `.iperf_udp_pair()`.
- Observability: `.stats()`, `.metadata()`, `.collect_artifacts(dir)`.
- Scenarios: `nanonet::experiment::{Scenario, run_scenario}` with `Runtime`.

`Runtime::set_link_params` accepts symmetric `LinkParams`;
`set_link_params_directional(a, b, a_to_b, b_to_a)` configures asymmetric
shaping. `LinkConfig::params_for(node)` returns the effective direction
parameters, and `Topology::connect_directional` builds asymmetric links.

## Hosts

`Host` represents a persistent network namespace:

- Identity/configuration: `.name()`, `.namespace()`, `.interfaces()`, `.ip()`,
  `.ipv6()`, `.gateway()`, `.mac()`, `.configured_mac()`, `.forwarding()`.
- Commands: `.run_shell()`, `.spawn_shell()`, `.spawn_shell_to_file()`,
  `.output_shell()`, `.spawn_program()`, `.spawn_background_program()`,
  `.run_program()`, `.wait_listening()`.
- Networking: `.ping()`, `.ping_stats()` (an unreachable target is 100% loss; an
  error means that `ping` could not run), `.add_neighbour()`,
  `.add_neighbour_with()`, `.add_address_to_interface()`.
- Counters: `.interface_counters(iface)` reads `/proc/net/dev` inside the
  namespace.

`Host::new(config)` uses the default namespace directory;
`Host::in_dir(config, dir)` places the namespace under a specific directory.

## Switches and OVSDB

`Switch` wraps a Linux bridge or OVS bridge with user-facing `.name()` and
`.kernel_name()` (lab-prefixed kernel/OVS name), `.kind()`, `.is_ovs()`,
`.controller()` and `.set_port_vlan(port, tag, trunks)`.

`nanonet::runtime::ovs` speaks OVSDB directly over the Unix socket:

- Bridges/ports: `list_bridges`, `bridge_exists`, `create_bridge`,
  `delete_bridge`, `list_ports`, `add_port`, `remove_port`.
- Controllers/QoS: `set_controller`, `set_fail_mode`, `set_stp`,
  `set_datapath_type`, `set_port_vlan`, `set_port_tag`, `set_port_trunks`.
- Inspection: `show()` returns bridge info including port tags/trunks.

`Switch::dump_flows()`, `.add_flow(flow)` and `.del_flows(matching)` manage
OpenFlow flows on OVS switches, and `.ofctl(command, args)` prepares any other
`ovs-ofctl` command. They require the `ovs-ofctl` tool.

## NAT and state

- `nanonet::runtime::NatGateway` configures the routed gateway namespace,
  upstream veth, root route, forwarding and optional masquerade cleanup.
- `nanonet::runtime::state` exposes state listing, cleanup, save/remove, process
  liveness and start-time validation for crash recovery.

## Link parameters

`LinkParams` fields map to native qdiscs:

- `bandwidth_kbps` — HTB root + leaf class rate/ceil.
- `delay`, `jitter`, `loss`, `corrupt`, `reorder`, `duplicate`,
  `max_queue_size` — netem leaf.
- Delay/jitter are one-way per direction; symmetric `delay: 5ms` gives about
  10 ms RTT per link. See [Link shaping](measurement.md).

Use `LinkParams::default()` to clear shaping.
