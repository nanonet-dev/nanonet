<p align="center">
  <img src="https://raw.githubusercontent.com/nanonet-dev/nanonet/refs/heads/main/assets/nanonet.svg" alt="nanonet logo" width="120" height="120">
</p>

<h1 align="center">nanonet</h1>

<p align="center">
  <img src="https://img.shields.io/badge/Language-Rust-orange?style=flat-square&logo=rust" alt="Language Rust">
  <img src="https://img.shields.io/badge/Platform-Linux-blue?style=flat-square&logo=linux" alt="Platform Linux">
  <img src="https://img.shields.io/badge/License-MIT-green?style=flat-square" alt="License MIT">
</p>

<p align="center">
  <strong>A lightweight, native Linux network emulator written in Rust.</strong>
</p>

> **Beta:** APIs and topology formats may still change between releases.

<p align="center">
  <img src="https://raw.githubusercontent.com/nanonet-dev/nanonet/refs/heads/main/assets/nanonet-terminal.svg" alt="nanonet terminal session: validate a topology, deploy one, ping between all hosts and open a shell inside a host" width="880">
</p>

<p align="center">
  <sub>Validate without privileges, deploy with real namespaces and links, run tests, and tear everything down.</sub>
</p>

**nanonet** builds network testbeds directly on the Linux kernel. Hosts are
persistent network namespaces, switches are Linux or Open vSwitch bridges, and
links are veth pairs shaped with HTB and netem. Deployment is performed through
`socket`/`setns`/`mount`, rtnetlink and the OVSDB JSON-RPC protocol — no `ip`,
`tc`, `brctl`, `ip netns` or `ovs-vsctl` subprocesses are required.

## Highlights

- **Declarative or code-driven** — describe topologies in YAML or build them with
  the Rust API; built-in `single`, `reversed`, `linear`, `tree` and `torus`
  templates plus a JSON schema for editors and CI.
- **Native data plane** — persistent netns hosts, Linux bridges, native OVSDB
  Open vSwitch management (including VLAN tags/trunks), controllers,
  IPv4/IPv6, static ARP/NDP, router forwarding and NAT.
- **Realistic links** — HTB bandwidth shaping and netem delay/jitter/loss/
  corrupt/reorder/duplication, per-direction asymmetric parameters, queue
  limits and GSO/TSO/GRO offload control.
- **Experiments built in** — timed scenarios, ping/latency/loss/throughput
  assertions, packet captures and reproducible artifact directories via
  `nanonet run`.
- **Safe lifecycle** — RAII teardown, crash-recovery state, lab-scoped namespace
  isolation for concurrent runs and cleanup of processes left in host
  namespaces.
- **Automation-friendly** — interactive shell, non-interactive `run`, HTTP/JSON
  daemon (`nanonet serve`), rootless user-namespace mode and `doctor` preflight
  checks.

## Install

### One-line installer (no Rust required)

```bash
curl -fsSL https://nanonet.dev/install.sh | sh
```

Installs a prebuilt Linux release binary (x86-64 or ARM64, any distribution) to
`/usr/local/bin`, asking for your `sudo` password if needed, so that `sudo
nanonet` works. Without `sudo` access it falls back to `~/.local/bin`. Set
`NANONET_INSTALL_DIR` to choose another directory, or `NANONET_VERSION=v0.1.5`
to pin a release.

### Cargo

```bash
# CLI: installs the `nanonet` binary
cargo install nanonet-cli
# or from a checkout
cargo install --path crates/nanonet-cli

# Rust library
cargo add nanonet

# Check prerequisites after installing
nanonet doctor
```

The CLI package is published as `nanonet-cli`; the Rust library is published as
`nanonet`.

## Quick start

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
    loss: 1
  - node_a: h2
    node_b: s1
```

Validate safely, then deploy:

```bash
# No root or kernel changes required
nanonet validate topology.yaml

# Deploy, test all host pairs and tear down
sudo nanonet up topology.yaml --test pingall

# Open the interactive shell (teardown happens on exit)
sudo nanonet up topology.yaml

# Deploy and immediately tear down
sudo nanonet up topology.yaml --no-repl
```

On kernels with unprivileged user and network namespaces, omit `sudo` and use:

```bash
nanonet --rootless up topology.yaml --test pingall
```

If `nanonet` lives in a user directory such as `~/.cargo/bin` (`cargo install`)
or `~/.local/bin`, `sudo` usually cannot find it; run
`sudo "$(command -v nanonet)" ...` instead.

## Experiments and automation

Run a timed scenario with assertions and collect reproducible artifacts:

```bash
nanonet run topology.yaml \
  --scenario scenario.yaml \
  --artifacts /tmp/nanonet-run
```

Manage a running topology from another terminal, or expose a JSON control
plane:

```bash
# Run a command inside a host namespace of an active deployment
sudo nanonet exec h1 -- ip addr

# Start the HTTP/JSON daemon on a private Unix socket (see docs/daemon.md)
sudo nanonet serve
```

Inside the interactive shell:

```text
nanonet> nodes
nanonet> pingall
nanonet> h1 ping -c 3 10.10.0.2
nanonet> h1 bash              # shell inside h1; `exit` returns here
nanonet> link h1 s1 delay=5ms,rev_delay=25ms,loss=1
nanonet> link h1 s1 clear
nanonet> stats
nanonet> exit
```

## CLI at a glance

| Command | Purpose |
|---|---|
| `nanonet up [yaml]` | Deploy a YAML topology or `--topo spec`, then open the shell |
| `nanonet validate <yaml>` | Parse and validate only; no root or kernel changes |
| `nanonet exec <host> -- <cmd...>` | Run a command in a deployed host namespace |
| `nanonet run <yaml>` | Deploy, run a scenario, collect artifacts and tear down |
| `nanonet serve [--listen ADDR]` | Run the HTTP/JSON control-plane daemon |
| `nanonet list` | Show running and stale deployments from state files |
| `nanonet clean [--force]` | Remove resources left by an interrupted run |
| `nanonet doctor` | Check kernel, capabilities, directories and optional tools |
| `nanonet upgrade` | Download the latest release, verify its checksum and replace this binary |
| `nanonet uninstall` | Remove the installed `nanonet` binary |
| `nanonet --rootless <cmd>` | Re-exec inside an unprivileged user namespace |

`up` supports `--topo`, `--switch`, `--controller`, `--mac`, `--arp`, `--nat`,
`--ipbase`, `--ipbase6`, `--prefixlen`, `--link`, `--test`, `--no-repl`,
`--name`, `--clean`, `--noecho` and `--xterm`. See the
[CLI & shell reference](docs/cli.md) for every option and REPL command.

## Requirements

- Linux with network namespaces, veth, bridges, `netem` and `htb`
- Rust 1.85+ (edition 2024) for building from source
- `CAP_NET_ADMIN` and `CAP_SYS_ADMIN` (or `--rootless` with unprivileged user
  namespaces enabled)
- Optional: `ping`, `iperf`/`iperf3`, Open vSwitch (`ovsdb-server`,
  `ovs-vswitchd`), `tcpdump`, `xterm`, `iptables`/`nft` for NAT masquerade

Run `nanonet doctor` to check a machine before deploying.

## Documentation

Comprehensive guides live in [`docs/`](docs/index.md):

| Guide | What it covers |
|---|---|
| [Getting started](docs/getting-started.md) | First deployment, shell usage, templates and tests |
| [YAML reference](docs/yaml-reference.md) | Topology schema, nodes, links, addressing and shaping |
| [CLI & shell reference](docs/cli.md) | Every `nanonet` command, option and interactive command |
| [Rust library guide](docs/library.md) | Building and controlling topologies from Rust |
| [Experiments & scenarios](docs/experiments.md) | Timed steps, assertions, captures and artifact directories |
| [HTTP daemon API](docs/daemon.md) | Remote control plane for labs, links, scenarios and artifacts |
| [Operations & packaging](docs/operations.md) | Rootless mode, containers, systemd, schema and CI |
| [Architecture](docs/architecture.md) | How namespaces, netlink, OVSDB, shaping and lifecycle work |
| [Shaping & measurement](docs/measurement.md) | Direction semantics, accuracy tests and tolerances |
| [Benchmarks & isolation](docs/benchmarks.md) | Deployment performance and concurrent lab naming |
| [Compatibility](docs/compatibility.md) | Feature matrix and current limitations |
| [Troubleshooting](docs/troubleshooting.md) | Common errors and fixes |
| [Development](docs/development.md) | Tests, environment overrides, releases and project layout |

## Examples

YAML topologies and scenarios are in [`examples/`](examples):

- [`topology.yaml`](examples/topology.yaml) — Linux bridges with shaped links
- [`openvswitch.yaml`](examples/openvswitch.yaml) — Open vSwitch and controller
- [`ipv6_arp.yaml`](examples/ipv6_arp.yaml) — IPv6, sequential MACs and static ARP
- [`nat.yaml`](examples/nat.yaml) — NAT gateway
- [`router_ovs_vlan.yaml`](examples/router_ovs_vlan.yaml) — router forwarding and OVS VLANs
- [`scenario.yaml`](examples/scenario.yaml) — timed scenario with checks and capture
- [`openflow_scenario.yaml`](examples/openflow_scenario.yaml) — scenario that adds and deletes OpenFlow flows

A starting point for Rust code is
[`crates/nanonet-core/examples/example1.rs`](crates/nanonet-core/examples/example1.rs).
Editor/CI validation schema:
[`schema/nanonet-topology.schema.json`](schema/nanonet-topology.schema.json).

## Project

- [Changelog](CHANGELOG.md)
- [Security policy](SECURITY.md)

## License

MIT — see [LICENSE](LICENSE).
