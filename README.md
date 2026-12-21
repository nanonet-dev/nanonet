<p align="center">
  <img src="https://raw.githubusercontent.com/nanonet-project/nanonet/refs/heads/main/assets/nanonet.svg" alt="nanonet logo" width="120" height="120">
</p>

<h1 align="center">nanonet</h1>

<p align="center">
  <img src="https://img.shields.io/badge/Language-Rust-orange?style=flat-square&logo=rust" alt="Language Rust">
  <img src="https://img.shields.io/badge/Platform-Linux-blue?style=flat-square&logo=linux" alt="Platform Linux">
  <img src="https://img.shields.io/badge/License-MIT-green?style=flat-square" alt="License MIT">
</p>

<p align="center">
  <strong>A lightweight, high-performance network emulator written natively in Rust.</strong>
</p>

> **⚠️ Beta Notice:** This project is in early beta. Features are incomplete, APIs are unstable, and breaking changes will occur. Not recommended for production use.

**nanonet** is a lightweight, native network emulator. Unlike tools that rely on spawning external shell commands for setup, **nanonet** interacts directly with the Linux kernel via system calls (`nix`), rtnetlink sockets, and the OVSDB JSON-RPC protocol.

## Two ways to use nanonet

| Layer | Published as | What it is | Use it when |
|---|---|---|---|
| `nanonet-core` | **`nanonet`** | Rust library: namespaces, veth, bridges, OVSDB, controllers, netlink, traffic control, NAT | You want to define and control a topology from Rust code |
| `nanonet-cli` | **`nanonet-cli`** | CLI entry point installing the `nanonet` binary | You want a YAML topology or built-in template plus an interactive shell |

```bash
# CLI: installs the `nanonet` executable
cargo install nanonet-cli
# or from a checkout
cargo install --path crates/nanonet-cli

# Rust library
cargo add nanonet
```

### Requirements

- Linux (network namespaces, veth, bridges and netem are required)
- Rust 1.85+ (edition 2024)
- Root privileges for deployment (`CAP_NET_ADMIN` and `CAP_SYS_ADMIN`)
- Optional: `ping` (`iputils-ping`), `iperf` or `iperf3` for tests
- Optional: Open vSwitch (`ovsdb-server`, `ovs-vswitchd`) for OVS switches
- Optional: `xterm` for terminal windows, `tcpdump` for packet capture
- Optional: `iptables` or `nft` for NAT masquerade (routing/forwarding is native)

`nanonet validate` does not touch the kernel and does not require root.

---

## Tutorial 1: define the topology in YAML

### 1. Create a topology file

Create `topology.yaml`:

```yaml
name: my-lab
ipbase: 10.10.0.0/16

nodes:
  - name: h1
    type: Host
    ip: 10.10.0.1
    subnet_mask: 24

  - name: h2
    type: Host
    ip: 10.10.0.2
    subnet_mask: 24

  - name: s1
    type: Switch
    switch_type: LinuxBridge

links:
  - node_a: h1
    node_b: s1
    bw: 10          # Mbps
    delay: 5ms
    jitter: 1ms
    max_queue_size: 100

  - node_a: h2
    node_b: s1
```

What this creates:

- `h1` and `h2` as isolated network namespaces.
- `s1` as a Linux bridge in the root namespace.
- Two veth pairs: `h1-eth0 <-> s1-eth1` and `h2-eth0 <-> s1-eth2`.
- A netem qdisc on both endpoints of `h1 <-> s1`, shaping it to 10 Mbps with 5 ms delay, 1 ms jitter and a 100-packet queue limit.

### 2. Validate without changing the kernel

```bash
nanonet validate topology.yaml
```

### 3. Deploy the topology

Deployment needs root. If `nanonet` was installed with `cargo install`, use its absolute path with `sudo`:

```bash
sudo "$(command -v nanonet)" up topology.yaml
```

You get an interactive shell:

```text
*** deployed 2 host(s), 1 bridge(s), 2 link(s)
*** Nanonet interactive shell. Type 'help' for commands.
nanonet>
```

### 4. Use the interactive shell

```text
nanonet> nodes
hosts:    h1 h2
switches: s1

nanonet> net
h1         10.10.0.1/24          h1-eth0
h2         10.10.0.2/24          h2-eth0

nanonet> h1 ping -c 3 10.10.0.2
nanonet> pingall
nanonet> pingpair h1 h2
nanonet> iperf h1 h2 2

nanonet> link h1 s1 delay=50ms,loss=1
nanonet> link h1 s1 down
nanonet> link h1 s1 up
nanonet> link h1 s1 clear

nanonet> sendCmd h1 python3 -m http.server 8000
nanonet> waitListening h1 8000
nanonet> pollOutput h1
nanonet> wait

nanonet> dumpNodeConnections
nanonet> h1 ip addr
nanonet> ovs-vsctl show
nanonet> exit
```

Leaving the shell tears the topology down and removes namespaces, bridges, veths and state files.

### 5. Run templates and tests without a YAML file

```bash
# Built-in topologies: single, reversed, linear, tree, torus
sudo "$(command -v nanonet)" up --topo single,4 --test pingall
sudo "$(command -v nanonet)" up --topo linear,3,2 --ipbase 10.20.0.0/16

# Deploy, test and tear down automatically
sudo "$(command -v nanonet)" up topology.yaml --test pingall
sudo "$(command -v nanonet)" up topology.yaml --test iperf
sudo "$(command -v nanonet)" up topology.yaml --no-repl

# Open vSwitch with a remote controller
sudo "$(command -v nanonet)" up --topo single,3 --switch ovs \
  --controller remote,ip=127.0.0.1,port=6653 --test pingall

# IPv6 automatic addressing, sequential MACs and static ARP
sudo "$(command -v nanonet)" up topology.yaml \
  --ipbase6 fd00:1::/64 --mac --arp

# NAT gateway connected to the first switch
sudo "$(command -v nanonet)" up --topo single,3 --nat
```

### 6. Access a running host from another terminal

```bash
sudo "$(command -v nanonet)" exec h1 -- ip addr
sudo "$(command -v nanonet)" exec h1 -- ping -c 3 10.10.0.2
```

This uses `setns` directly; it does not invoke `ip netns exec`. `exec` also resolves
hosts deployed with custom `NANONET_NETNS_DIR` directories from state files.

### YAML reference

Top-level fields:

| Field | Required | Description |
|---|---|---|
| `name` | No | Topology name (default `topology`) |
| `ipbase` | No | IPv4 CIDR for automatic host allocation (default `10.0.0.0/8`) |
| `ipbase6` | No | IPv6 CIDR for automatic host allocation |
| `arp` | No | Install static ARP/NDP entries between hosts (default `false`) |
| `nat` | No | Add a NAT gateway `nat0` connected to the first switch |
| `controller` | No | Controller spec: `none`, `default`, `remote,ip=...,port=...`, `cmd=...` |
| `nodes` | Yes | Host and switch definitions |
| `links` | No | Links between nodes |

Host fields:

| Field | Required | Description |
|---|---|---|
| `name` | Yes | Unique node name |
| `type` | No | `Host` or `Switch`; inferred if omitted |
| `ip` | No | IPv4/IPv6 address; a CIDR suffix such as `10.0.0.1/24` is accepted |
| `ipv6` | No | Explicit IPv6 address |
| `subnet_mask` | No | Prefix length (default `8`); also used for IPv6 when `ipv6` is set |
| `gateway` | No | Default gateway address |
| `mac` | No | Explicit MAC address (applied to the first interface) |
| `forwarding` | No | Enable IPv4/IPv6 forwarding inside the namespace (router mode, default `false`) |

Switch fields:

| Field | Required | Description |
|---|---|---|
| `name` | Yes | Unique node name; also the bridge name (max 15 characters) |
| `type` | No | Should be `Switch` |
| `switch_type` | No | `LinuxBridge` (default) or `OpenvSwitch` |
| `controller` | No | Per-switch OVS controller target |

Link fields:

| Field | Required | Description |
|---|---|---|
| `node_a` / `a` | Yes | First endpoint |
| `node_b` / `b` | Yes | Second endpoint |
| `bw` / `bandwidth` | No | Bandwidth in Mbps |
| `delay` | No | One-way delay, e.g. `5ms`, `250us`, `1s` |
| `jitter` | No | Delay variation; requires `delay` |
| `loss` | No | Packet loss percentage |
| `corrupt` | No | Packet corruption percentage |
| `duplicate` / `dup` | No | Packet duplication percentage |
| `reorder` | No | Packet reordering percentage; requires `delay` |
| `max_queue_size` | No | netem queue limit in packets (default `1000`) |
| `reverse` | No | Optional map of `bw`, `delay`, `jitter`, `loss`, `corrupt`, `reorder`, `duplicate`, `max_queue_size` overriding the `node_b -> node_a` direction |
| `vlan` | No | OVS access VLAN tag (0-4095) on the switch endpoint |
| `vlan_trunks` | No | OVS trunk VLAN list on the switch endpoint |

A qdisc on an endpoint shapes traffic leaving that endpoint. `node_a -> node_b`
uses the top-level fields and `node_b -> node_a` uses `reverse` fields (or the
same values when `reverse` is omitted). Delay and jitter are one-way per
direction, so a symmetric `delay: 5ms` link yields roughly 10 ms RTT.

### CLI reference

```text
nanonet up [TOPOLOGY.yaml] [OPTIONS]   Deploy and open the interactive shell
nanonet validate <TOPOLOGY.yaml>       Parse and validate only
nanonet exec <host> -- <cmd...>        Run a command in a deployed host
nanonet list                           Show running and stale topologies
nanonet clean [--force]                Remove resources left by a crash
nanonet run <TOPOLOGY.yaml> [--scenario scenario.yaml] [--artifacts dir]
                                       Deploy, run checks, collect artifacts, tear down
nanonet serve [--listen 127.0.0.1:8080]
                                       Run the HTTP/JSON control-plane daemon
nanonet doctor                         Check kernel, capabilities and tools
nanonet --rootless <command>           Re-exec inside an unprivileged user namespace
```

`nanonet up` options:

| Option | Description |
|---|---|
| `--topo <spec>` | Build a template instead of a YAML file: `single,n`, `reversed,n`, `linear,k[,n]`, `tree,depth,fanout`, `torus,rows,cols` |
| `--switch lxbr\|ovs` | Switch backend (`linuxbridge` default, `openvswitch`) |
| `--controller <spec>` | `none`, `default`/`standalone`, `remote,ip=...,port=...`, `cmd=...` |
| `--mac` | Sequential MAC addresses |
| `--arp` | Static ARP/NDP entries for all host pairs |
| `--nat` | Add a NAT gateway node `nat0` connected to the first switch |
| `--ipbase <CIDR>` | Override the IPv4 allocation range |
| `--ipbase6 <CIDR>` | Set the IPv6 allocation range |
| `--prefixlen <n>` | Override host prefix length |
| `--link <spec>` | Default link parameters, e.g. `tc,bw=10,delay=5ms,loss=1` |
| `--test pingall\|pingpair\|iperf` | Run a test after deployment, then tear down |
| `--no-repl` | Deploy and tear down immediately |
| `--name <name>` | Override the topology name |
| `--clean` | Clean stale resources before deploying |
| `--noecho` | Start with command echo disabled |
| `--xterm` | Open an xterm window for every host |

### REPL reference

| Command | Description |
|---|---|
| `nodes` | List hosts and switches |
| `net` | Show host addresses, gateways and interfaces |
| `dump` | Show nodes and links |
| `links` / `intfs` / `ports` | List links, interfaces or switch ports |
| `dumpNodeConnections` / `dumpPorts` | Show node connections / switch ports |
| `stats` | Show per-interface byte/packet/error/drop counters |
| `metadata` | Show version, kernel, topology hash and topology counts |
| `artifacts <dir>` | Write metadata, topology, stats and host diagnostics |
| `scenario <file>` | Run a timed scenario with assertions |
| `pingall [timeout]` | Ping every pair of hosts |
| `pingallfull [timeout]` | Ping every ordered pair of hosts |
| `pingpair <h1> <h2>` | Ping one pair of hosts |
| `iperf <h1> <h2> [secs]` | TCP throughput test |
| `iperfudp <h1> <h2> [secs]` | UDP throughput test |
| `link <n1> <n2> up\|down` | Enable or disable a link |
| `link <n1> <n2> bw=10,delay=5ms,loss=1` | Replace link shaping (supports `rev_*` overrides for asymmetry) |
| `link <n1> <n2> clear` | Remove link shaping |
| `<host> <command...>` | Run a command inside a host namespace |
| `sendCmd <host> <command...>` | Start a command in the background |
| `pollOutput <host>` | Show new output from a background command |
| `wait` | Wait for background commands to finish |
| `xterm [host...]` / `gterm [host...]` | Open terminal windows inside hosts |
| `tcpdump <host> [args...]` | Run tcpdump inside a host namespace |
| `waitListening <host> <port> [timeout]` | Wait for a host TCP port to listen |
| `ovs-vsctl show\|list-br\|list-ports\|add-br\|del-br\|add-port\|del-port\|set-controller\|del-controller\|set-fail-mode` | Manage OVS through OVSDB |
| `ovs-vsctl set port <port> tag=<id> trunks=<a,b>` | Configure OVS VLAN tag/trunks |
| `dpctl show\|dump-ports [bridge]` | Show OVS bridge information |
| `sh <command...>` | Run a command in the root namespace |
| `source <file>` | Execute a list of REPL commands |
| `time` / `noecho` | Toggle command timing / sourced-command echo |
| `help` | Show command help |
| `exit` / `quit` | Tear down and exit |

Host commands are interpreted with `/bin/sh -c` inside the host namespace, so pipes,
redirection and shell syntax work. There is no persistent shell per host.

---

## Tutorial 2: define the topology in Rust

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
        .add_host("h1", "10.10.0.1/24", 24)
        .add_host("h2", "10.10.0.2/24", 24)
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

Notable library APIs:

- `Topology`: `.with_ipbase6()`, `.with_prefix_len()`, `.with_mac_policy()`,
  `.with_static_arp()`, `.with_controller()`, `.with_nat()`,
  `.from_template("linear,3,2", SwitchType::LinuxBridge)`, `.override_switch_type()`,
  `.override_link_params()`.
- `Runtime`: `.deploy()`, `.hosts()`, `.bridges()`, `.controllers()`, `.links()`,
  `.host()`, `.switch()`, `.set_link_state()`, `.set_link_params()`,
  `.set_switch_controller()`, `.ping_all()`, `.ping_pair()`, `.iperf_pair()`,
  `.iperf_udp_pair()`, `.nat_gateway()`, `.teardown()`, RAII `Drop`.
- `Host`: `.namespace()`, `.interfaces()`, `.ip()`, `.ipv6()`, `.gateway()`, `.mac()`,
  `.run_shell()`, `.spawn_shell()`, `.spawn_shell_to_file()`, `.output_shell()`,
  `.spawn_program()`, `.run_program()`, `.wait_listening()`, `.ping()`,
  `.add_neighbour()`.
- `nanonet::runtime::ovs`: native OVSDB helpers (`create_bridge`, `delete_bridge`,
  `add_port`, `remove_port`, `set_controller`, `set_fail_mode`, `set_stp`, `show`, ...).
- `nanonet::runtime::NatGateway`: routed NAT gateway setup and cleanup.
- `nanonet::topology::templates::TopoSpec`: parse and build built-in templates.

---

## How nanonet works

### Hosts

A **Host** is a persistent Linux **network namespace** (`netns`) backed by a bind
mount in `/run/netns`. Each host gets its own loopback, routing table, firewall rules
and network interfaces. Commands execute inside the namespace with `setns`.

### Switches

- **Linux bridge** (`LinuxBridge`): a Linux bridge in the root namespace with
  `s1-ethN` ports.
- **Open vSwitch** (`OpenvSwitch`): nanonet speaks the **OVSDB JSON-RPC protocol**
  directly over `/var/run/openvswitch/db.sock` (or `NANONET_OVS_DB_SOCK`) to create
  bridges, ports, interfaces, controllers and fail modes, then manages veth ports
  and traffic shaping natively. `ovs-vsctl` and `ovs-ofctl` are not invoked.

### Controllers and SDN

Controller specs support:

- `default` / `standalone`: OVS standalone learning (no external controller)
- `none`: no controller configuration
- `remote,ip=127.0.0.1,port=6653` or `remote,target=tcp:...`: attach OVS to a
  remote OpenFlow controller (`fail_mode=secure`)
- `cmd=<command>,ip=...,port=...`: spawn a controller process, wait for its TCP
  target to listen, connect switches to it, and kill it during teardown.

Per-switch `controller` fields in YAML override the topology-level controller.

### Links and traffic control

Each link is a **veth pair**. Link characteristics are applied natively via
rtnetlink: bandwidth uses an **HTB** root qdisc and leaf class, while latency,
jitter, packet loss, corruption, reordering, duplication and `max_queue_size`
are applied with a **netem** leaf (`TCA_OPTIONS` encoded directly, with no `tc`
subprocess). GSO/TSO/GRO offloads are disabled on link interfaces so shaping is
not bypassed by segmentation offload. Link shaping can be replaced or cleared at
runtime (`set_link_params`, `set_link_params_directional` / REPL `link ... clear`).

### Daemon, packaging and operations

- `nanonet serve --listen 127.0.0.1:8080` exposes a JSON HTTP API for deploying
  labs, executing commands, changing links, running scenarios, collecting
  artifacts and tearing down; see [`docs/daemon.md`](docs/daemon.md).
- `nanonet doctor` checks capabilities, user namespaces, directories, cgroup v2
  and optional tools with actionable output.
- `--rootless` re-executes inside `unshare -Urmn` with per-UID temporary
  directories. See [`docs/operations.md`](docs/operations.md) for rootless use,
  container build, systemd unit and CI.
- [`schema/nanonet-topology.schema.json`](schema/nanonet-topology.schema.json)
  provides editor/CI schema validation for YAML topologies.

### Experiments and observability

`nanonet run` executes timed scenarios (link down/up, link reshaping, commands,
packet captures), evaluates ping/latency/loss/throughput assertions and writes
a reproducible artifact directory with metadata, topology, per-interface
counters and host diagnostics. See [`docs/experiments.md`](docs/experiments.md)
and [`examples/scenario.yaml`](examples/scenario.yaml).

### VLANs, routers and IPv6

- OVS switch ports support access VLAN tags (`vlan`) and trunk VLAN lists
  (`vlan_trunks`) in YAML, via `Topology::set_link_vlan`, `Switch::set_port_vlan`
  and the REPL `ovs-vsctl set port <port> tag=10 trunks=10,20`.
- Any host can be turned into a router with `forwarding: true` (or
  `Topology::set_host_forwarding`); `Host::add_address_to_interface` assigns
  addresses to additional interfaces inside the namespace.

### IPv6, MAC/ARP, NAT and state

- IPv6 auto-allocation from `ipbase6`; explicit IPv6 addresses and gateways supported.
- Sequential MAC policy (`--mac`), static ARP/NDP entries (`--arp`).
- NAT gateway node (`nat0`) with an upstream veth to the root namespace, topology
  routes, forwarding, and saved/restored `ip_forward`. Masquerade is configured with
  `iptables` or `nft` when available; routing/forwarding itself is native.
- Crash-recovery state in `/run/nanonet` records hosts, bridges, OVS bridges, links,
  NAT cleanup data and owning process start time. Teardown kills processes left in
  host namespaces and removes root-side veth ends explicitly.

### Native invariants

Production setup and teardown does not invoke `ip`, `tc`, `brctl`, `ip netns`,
`ovs-vsctl`, or `ovs-ofctl`. OVSDB is spoken natively. The only subprocesses are
user workloads (`ping`, `iperf`, `/bin/sh -c ...`, `xterm`, `tcpdump`, spawned
controllers) and optional `iptables`/`nft` for NAT masquerade when installed.

---

## Troubleshooting

### `sudo: nanonet: command not found`

`cargo install` puts binaries in `~/.cargo/bin`, often absent from root's `PATH`:

```bash
sudo "$(command -v nanonet)" up topology.yaml
```

### `not running as root`

Run deployment with `sudo`; `nanonet validate` works without root.

### `namespace 'h1' already exists` or stale resources

```bash
sudo "$(command -v nanonet)" list
sudo "$(command -v nanonet)" clean
```

If the owning process is still active, `clean` skips it unless `--force` is passed.
Process start times are recorded to avoid PID-reuse false positives.

### OVS errors

Start `ovsdb-server` and `ovs-vswitchd` on the host, or point `NANONET_OVS_DB_SOCK`
at a private OVSDB socket.

### `ping` / `iperf` / `iperf3` missing

Install `iputils-ping` and `iperf`/`iperf3`. `pingall`/`pingpair` use the system
`ping`; throughput tests prefer `iperf` and fall back to `iperf3`.

### NAT external connectivity

The NAT node and routing/forwarding are native. For masquerade install `iptables` or
`nft`; without either, the NAT gateway can still route to networks reachable from
the root namespace that have return routes.

---

## Compatibility and current limitations

See [`docs/compatibility.md`](docs/compatibility.md) for the detailed feature
matrix. Highlights:

- Linux bridges and Open vSwitch (via native OVSDB) are supported, including OVS
  access VLAN tags and trunk VLAN lists.
- Controllers: standalone, remote target and spawned process; `dpctl dump-flows` and
  `ovs-ofctl` flow manipulation are not implemented yet.
- IPv4 and IPv6 automatic addressing are supported; IPv6 gateway/NAT masquerade is
  limited to explicit configuration.
- No persistent per-host shell (`cd`/variables do not survive between host commands).
- No CPU cgroups, `privateDirs`, GUI topology editor, or wireless/radio support.
- Routers/default routes can be configured per host via `gateway` and
  `forwarding`; dynamic routing protocols are not built in.
- Bandwidth shaping and per-direction/asymmetric link parameters are supported.
  See [`docs/measurement.md`](docs/measurement.md) for shaping semantics and
  measurement tests.

---

## Project structure

```text
nanonet/
├── assets/                      # Design assets
├── crates/
│   ├── nanonet-core/            # Library published as `nanonet`
│   │   ├── src/topology.rs      # Blueprint, YAML parsing, validation, address allocation
│   │   ├── src/topology/        # Template builders (single/linear/tree/torus)
│   │   ├── src/config.rs        # Host/switch/link/controller configuration types
│   │   └── src/runtime/         # Namespaces, rtnetlink, hosts, switches, OVSDB,
│   │                            # controllers, netem, NAT, state, exec
│   └── nanonet-cli/             # CLI published as `nanonet-cli`, binary `nanonet`
├── docs/                        # Architecture and compatibility notes
├── examples/                    # YAML topology examples
└── README.md
```

---

## Development

```bash
# Format, lint and unit/integration tests
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# Root/user-namespace runtime integration tests
unshare -Urmn cargo test -p nanonet --test runtime -- --ignored --test-threads=1

# Smoke test deployment without root inside a user namespace
mkdir -p /tmp/nanonet/netns /tmp/nanonet/run
unshare -Urmn env \
  NANONET_NETNS_DIR=/tmp/nanonet/netns \
  NANONET_RUN_DIR=/tmp/nanonet/run \
  target/debug/nanonet up examples/topology.yaml --test pingall
```

`NANONET_NETNS_DIR` and `NANONET_RUN_DIR` override `/run/netns` and `/run/nanonet`
for tests; production runs should use defaults. `NANONET_OVS_DB_SOCK` overrides the
OVSDB socket path. The CLI test suite includes optional private OVSDB/vSwitchd smoke
tests when those tools are available.

### Publishing a release

Publish the library before the CLI:

```bash
cargo publish -p nanonet
cargo publish -p nanonet-cli
```

Keep versions in `crates/nanonet-core/Cargo.toml` and the `nanonet` dependency version
in `crates/nanonet-cli/Cargo.toml` aligned.

---

## License

This project is licensed under the MIT License:

```text
MIT License

Copyright (c) 2026 nanonet contributors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```
