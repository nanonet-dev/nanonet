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

**nanonet** is inspired by [Mininet](https://github.com/mininet/mininet)'s approach to network emulation, bringing the same paradigm to a modern Rust-native implementation. Unlike traditional tools that rely on spawning external bash processes (like `ip netns exec`), **nanonet** interacts directly with the Linux kernel via native system calls (`nix`) and Netlink sockets (`rtnetlink`).

---

## Two ways to use nanonet

Nanonet is split into two crates:

| Crate | Published as | What it is | Use it when |
|---|---|---|---|
| `nanonet-core` | **`nanonet`** | The backend library: namespaces, veth, bridges, netlink, traffic control | You want to define and control a topology from Rust code |
| `nanonet-cli` | **`nanonet-cli`** | The CLI entry point. Installs the `nanonet` binary | You want to define a topology in YAML and use the interactive shell |

```bash
# CLI: installs the `nanonet` executable
cargo install nanonet-cli

# Rust library
cargo add nanonet
```

From a local checkout, use:

```bash
cargo install --path crates/nanonet-cli
```

### Requirements

- Linux (network namespaces, veth, bridges and netem are required)
- Rust 1.85+ (edition 2024)
- Root privileges for deployment (`CAP_NET_ADMIN` and `CAP_SYS_ADMIN`)
- `ping` (usually from `iputils-ping`) if you want to use `pingall`

`nanonet validate` does not touch the kernel and does not require root.

---

## Tutorial 1: define the topology in YAML

This is the fastest way to get started and the normal workflow for the CLI.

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

  - node_a: h2
    node_b: s1
```

What this creates:

- `h1` and `h2` as isolated network namespaces.
- `s1` as a Linux bridge in the root namespace.
- Two veth pairs: `h1-eth0 <-> s1-eth1` and `h2-eth0 <-> s1-eth2`.
- A netem qdisc on both endpoints of the `h1 <-> s1` link, shaping it to
  10 Mbps with 5 ms delay and 1 ms jitter.

### 2. Validate without changing the kernel

```bash
nanonet validate topology.yaml
```

Expected output:

```text
*** topology 'my-lab': 2 host(s), 1 switch(es), 2 link(s)
    host   h1 10.10.0.1/24
    host   h2 10.10.0.2/24
    switch s1 (linux_bridge)
    link   h1 <-> s1
    link   h2 <-> s1
*** topology is valid
```

### 3. Deploy the topology

Deployment needs root. If `nanonet` was installed with `cargo install`, it is
probably in `~/.cargo/bin`; use the absolute path so `sudo` can find it:

```bash
sudo "$(command -v nanonet)" up topology.yaml
```

You will get an interactive shell:

```text
*** deployed 2 host(s), 1 bridge(s), 2 link(s)
*** Nanonet interactive shell. Type 'help' for commands.
nanonet>
```

### 4. Use the interactive shell

Commands are typed at the `nanonet>` prompt. To run a command inside a host,
prefix it with the host name:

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

nanonet> link h1 s1 delay=50ms,loss=1
nanonet> link h1 s1 down
nanonet> pingpair h1 h2
nanonet> link h1 s1 up

nanonet> h1 ip addr
nanonet> h2 ip route

nanonet> exit
```

Leaving the shell tears the topology down and removes the namespaces,
bridges and veths.

### 5. Run a test without opening the shell

This is useful for scripts and CI:

```bash
# Deploy, ping every pair of hosts, then tear down
sudo "$(command -v nanonet)" up topology.yaml --test pingall

# Deploy and immediately tear down
sudo "$(command -v nanonet)" up topology.yaml --no-repl
```

### 6. Access a running host from another terminal

While `nanonet up` is running, open a second terminal:

```bash
sudo "$(command -v nanonet)" exec h1 -- ip addr
sudo "$(command -v nanonet)" exec h1 -- ping -c 3 10.10.0.2
```

This uses `setns` directly; it does not invoke `ip netns exec`.

### YAML reference

Top-level fields:

| Field | Required | Description |
|---|---|---|
| `name` | No | Topology name, used for state and display (default `topology`) |
| `ipbase` | No | IPv4 CIDR used to allocate addresses for hosts without `ip` (default `10.0.0.0/8`) |
| `nodes` | Yes | List of host and switch definitions |
| `links` | No | List of links between nodes |

Host fields:

| Field | Required | Description |
|---|---|---|
| `name` | Yes | Unique node name |
| `type` | No | `Host` or `Switch`; inferred if omitted |
| `ip` | No | IPv4/IPv6 address. A CIDR suffix such as `10.0.0.1/24` is accepted |
| `subnet_mask` | No | Prefix length, default `8`; ignored when `ip` contains `/prefix` |

If `ip` is omitted, the address is allocated from `ipbase` and duplicate
addresses are rejected.

Switch fields:

| Field | Required | Description |
|---|---|---|
| `name` | Yes | Unique node name; also the bridge name (max 15 characters) |
| `type` | No | Should be `Switch` |
| `switch_type` | No | `LinuxBridge` (default). `OpenvSwitch` is parsed but not implemented yet |
| `controller` | No | OVS controller target; reserved for future OVS support |

Link fields:

| Field | Required | Description |
|---|---|---|
| `node_a` | Yes | First endpoint |
| `node_b` | Yes | Second endpoint |
| `bw` | No | Bandwidth in Mbps |
| `delay` | No | One-way delay, e.g. `5ms`, `250us`, `1s` |
| `jitter` | No | Delay variation; requires `delay` |
| `loss` | No | Packet loss percentage |
| `corrupt` | No | Packet corruption percentage |
| `reorder` | No | Packet reordering percentage |

Traffic-control parameters are applied to **both endpoints** of the link.

### CLI reference

```text
nanonet up <topology.yaml> [OPTIONS]   Deploy and open the interactive shell
nanonet validate <topology.yaml>       Parse and validate only
nanonet exec <host> -- <cmd...>        Run a command in a deployed host
nanonet list                           Show running and stale topologies
nanonet clean [--force]                Remove resources left by a crash
```

`nanonet up` options:

| Option | Description |
|---|---|
| `--test pingall` | Run a ping test after deployment, then tear down |
| `--no-repl` | Deploy and tear down immediately |
| `--ipbase <CIDR>` | Override the automatic address range |
| `--name <name>` | Override the topology name |

### REPL reference

| Command | Description |
|---|---|
| `nodes` | List hosts and switches |
| `net` | Show host addresses and interfaces |
| `dump` | Show nodes and links |
| `links` | List links |
| `intfs` | List interfaces |
| `ports` | List switch ports |
| `pingall [timeout]` | Ping every pair of hosts |
| `pingpair <h1> <h2>` | Ping one pair of hosts |
| `link <n1> <n2> up\|down` | Enable or disable a link |
| `link <n1> <n2> bw=10,delay=5ms,loss=1` | Replace link shaping |
| `<host> <command...>` | Run a command inside a host namespace |
| `sh <command...>` | Run a command in the root namespace |
| `source <file>` | Execute a list of REPL commands |
| `help` | Show command help |
| `exit` / `quit` | Tear down and exit |

Host commands are interpreted with `/bin/sh -c` inside the host namespace,
so pipes, redirection and shell syntax work. There is no persistent shell per
host, so `cd` and shell variables do not survive between commands.

---

## Tutorial 2: define the topology in Rust

Use the **`nanonet`** crate when you want programmatic control instead of a
YAML file: custom test harnesses, dynamic topology changes, integration with
your own tools, or embedding emulation in a larger Rust application.

### 1. Create a project

```bash
cargo new nanonet-demo
cd nanonet-demo
cargo add nanonet
```

Your `Cargo.toml` should contain:

```toml
[package]
name = "nanonet-demo"
version = "0.1.0"
edition = "2024"

[dependencies]
nanonet = "0.2"
```

### 2. Write the topology

Replace `src/main.rs` with:

```rust
use std::time::Duration;

use nanonet::config::{LinkParams, SwitchType};
use nanonet::runtime::Runtime;
use nanonet::topology::Topology;

fn main() -> nanonet::Result<()> {
    let topology = Topology::new()
        .with_name("rust-demo")
        .with_ipbase("10.10.0.0/16")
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
                loss: None,
                corrupt: None,
                reorder: None,
            },
        )
        .connect("h2", "s1")
        .build()?;

    let runtime = Runtime::deploy(topology)?;

    println!(
        "deployed {} hosts and {} links",
        runtime.hosts().len(),
        runtime.links().len()
    );

    let summary = runtime.ping_all(2);
    println!("pingall: {}/{} passed", summary.passed, summary.total);

    runtime
        .host("h1")
        .expect("h1 must exist")
        .run_shell("ping -c 3 10.10.0.2")?;

    println!("Press Enter to tear down...");
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;

    // `runtime` is dropped here: namespaces, bridges, veths and state are
    // cleaned up automatically.
    Ok(())
}
```

### 3. Build as your user, run as root

Do not run `cargo run` under `sudo`; build first, then run the binary with
the required privileges:

```bash
cargo build
sudo ./target/debug/nanonet-demo
```

The library performs the same native operations as the CLI:

- `Topology` is the declarative blueprint. Builder errors are collected and
  returned by `build()`, so invalid topologies never panic.
- `Runtime::deploy()` creates namespaces, bridges, veths and qdiscs.
- `Runtime` implements `Drop`, so a normal return or an error unwinds the
  topology automatically.
- `Runtime::ping_all()`, `Runtime::ping_pair()`, `Runtime::host()`,
  `Runtime::set_link_state()` and `Runtime::set_link_params()` let you drive
  the running emulation from Rust.

### 4. Control the running topology

A few useful operations:

```rust
// Run a command in a host and inherit stdio.
runtime
    .host("h1")
    .expect("h1 must exist")
    .run_shell("ip addr")?;

// Disable and re-enable every link between h1 and s1.
runtime.set_link_state("h1", "s1", false)?;
runtime.set_link_state("h1", "s1", true)?;

// Replace link shaping at runtime.
let params = LinkParams {
    delay: Some(Duration::from_millis(50)),
    loss: Some(1.0),
    ..LinkParams::default()
};
runtime.set_link_params("h1", "s1", &params)?;
```

### Library notes

- The crate is published as **`nanonet`** even though its source directory is
  `crates/nanonet-core`.
- Deployment requires root, exactly like the CLI.
- `ping_all`/`ping_pair` invoke the system `ping` inside each namespace.
- In a library process, Ctrl-C or `SIGKILL` prevents `Drop` from running.
  A provisional state file is written before deployment, so leftovers can be
  removed with `sudo "$(command -v nanonet)" clean`.
- Use `Runtime::deploy()` in a scope where you control shutdown, or install
  your own signal handler and call `runtime.teardown()`.

---

## How nanonet works

When you deploy a topology, nanonet translates the blueprint into native Linux
kernel primitives.

### Hosts

A **Host** is a persistent Linux **network namespace** (`netns`). Each host
gets its own isolated loopback interface, routing table, firewall rules and
network interfaces. Commands are executed inside the namespace with the
`setns` system call.

### Switches

A **Switch** is a Linux bridge in the root namespace. The bridge performs
normal Layer 2 learning and forwarding. Each switch port is a veth interface
named after the switch and its port number, for example `s1-eth1`.

**Open vSwitch / SDN:** OVS is parsed by the YAML loader but is not
implemented yet. Deploying a topology with an `OpenvSwitch` node returns an
explicit "unsupported feature" error. Native OVSDB/OpenFlow support is on the
roadmap.

### Links and traffic control

Each link is a **veth pair**. One end is moved into the host namespace; the
other stays in the root namespace attached to the bridge.

Link characteristics are applied natively through Linux **traffic control**
and **netem**. Nanonet encodes the qdisc directly in netlink messages; it does
not spawn `tc`. Supported emulation includes bandwidth shaping, latency,
jitter, packet loss, corruption and reordering.

All setup and teardown is done through `setns`/`mount` and rtnetlink. The only
external programs used are the workload commands the user asks to run inside a
host (for example `ping` or `iperf`), never `ip`, `tc` or `brctl`.

---

## Troubleshooting

### `sudo: nanonet: command not found`

`cargo install` puts binaries in `~/.cargo/bin`, which is often not in root's
`PATH`. Use:

```bash
sudo "$(command -v nanonet)" up topology.yaml
```

or:

```bash
sudo env "PATH=$PATH" nanonet up topology.yaml
```

### `not running as root`

Run the deployment with `sudo`. `nanonet validate` works without root.

### `namespace 'h1' already exists`

A previous run was interrupted. Clean up state and resources:

```bash
sudo "$(command -v nanonet)" list
sudo "$(command -v nanonet)" clean
```

If the owning process is still active, `clean` skips it unless you pass
`--force`.

### `ping: command not found`

Install `iputils-ping` (Debian/Ubuntu) or your distribution's equivalent.
`pingall` and `pingpair` use the system `ping` binary inside each host.

### Deployment fails with an Open vSwitch error

OVS is not implemented in this release. Use `switch_type: LinuxBridge` or
remove the OVS node.

---

## Current limitations

- Linux bridges only; Open vSwitch is not implemented yet.
- IPv4 automatic addressing; explicit IPv6 addresses are accepted, but
  automatic IPv6 allocation is not implemented.
- Each host command runs on demand; there is no persistent per-host shell,
  so `cd` and shell variables do not survive between host commands.
- `<host>` commands are interpreted by `/bin/sh -c`, matching Mininet's
  command behavior inside the namespace.
- Routers and default routes are not configured yet; hosts receive connected
  routes from their address assignment.
- Bandwidth shaping uses netem's rate support rather than TBF/HTB classes.

---

## Project structure

```text
nanonet/
├── assets/                 # Design assets and project icons
├── crates/
│   ├── nanonet-core/       # Library published as `nanonet`
│   │   ├── src/topology.rs # Blueprint, YAML parsing, validation
│   │   └── src/runtime/    # Namespaces, netlink, hosts, bridges, links, tc
│   └── nanonet-cli/        # CLI published as `nanonet-cli`, binary `nanonet`
├── docs/                   # Architecture notes
├── examples/               # YAML topology examples
└── README.md
```

---

## Development

```bash
# Format, lint and test
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# Deploy an example (requires root)
cargo build --release
sudo ./target/release/nanonet up examples/topology.yaml --test pingall
```

The integration smoke test can also run without root inside a user namespace:

```bash
mkdir -p /tmp/nanonet/netns /tmp/nanonet/run
unshare -Urmn env \
  NANONET_NETNS_DIR=/tmp/nanonet/netns \
  NANONET_RUN_DIR=/tmp/nanonet/run \
  target/debug/nanonet up examples/topology.yaml --test pingall
```

`NANONET_NETNS_DIR` and `NANONET_RUN_DIR` override the default `/run/netns`
and `/run/nanonet` directories. They exist for testing; production runs
should use the defaults.

See [`docs/architecture.md`](docs/architecture.md) for implementation details.

### Publishing a release

The library must be published before the CLI, because the CLI depends on the
published `nanonet` version:

```bash
cargo publish -p nanonet
cargo publish -p nanonet-cli
```

Keep the version in `crates/nanonet-core/Cargo.toml` and the `nanonet`
dependency version in `crates/nanonet-cli/Cargo.toml` aligned.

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
