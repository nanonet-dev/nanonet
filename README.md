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
  <strong>A lightweight, native Linux network emulator written in Rust.</strong>
</p>

> **Beta:** APIs and topology formats may still change between releases.

**nanonet** builds network testbeds directly on the Linux kernel. Hosts are
persistent network namespaces, switches are Linux or Open vSwitch bridges, and
links are veth pairs shaped with HTB and netem. Deployment is performed through
`socket`/`setns`/`mount`, rtnetlink and the OVSDB JSON-RPC protocol — no `ip`,
`tc`, `brctl`, `ip netns` or `ovs-vsctl` subprocesses are required.

## Highlights

- **Declarative or code-driven** — describe topologies in YAML or build them with
  the Rust API; built-in `single`, `reversed`, `linear`, `tree` and `torus`
  templates.
- **Native data plane** — persistent netns hosts, Linux bridges, native OVSDB
  Open vSwitch management, controllers, IPv4/IPv6, static ARP/NDP and NAT.
- **Realistic links** — HTB bandwidth shaping, netem delay/jitter/loss/corrupt/
  reorder/duplication, per-direction asymmetry, and offload control.
- **Experiments built in** — timed scenarios, ping/latency/loss/throughput
  assertions, packet captures and reproducible artifact directories.
- **Safe lifecycle** — RAII teardown, crash-recovery state, lab-scoped namespace
  isolation for concurrent runs.
- **Automation-friendly** — interactive shell, non-interactive `run`, HTTP/JSON
  daemon, rootless user-namespace mode and `doctor` preflight checks.

## Install

```bash
# CLI: installs the `nanonet` binary
cargo install nanonet-cli
# or from a checkout
cargo install --path crates/nanonet-cli

# Rust library
cargo add nanonet
```

## Quick start

```yaml
# topology.yaml
name: my-lab
nodes:
  - name: h1
    ip: 10.10.0.1
  - name: h2
    ip: 10.10.0.2
  - name: s1
    switch_type: LinuxBridge
links:
  - node_a: h1
    node_b: s1
    bw: 10
    delay: 5ms
    loss: 1
  - node_a: h2
    node_b: s1
```

```bash
nanonet validate topology.yaml
sudo "$(command -v nanonet)" up topology.yaml --test pingall
sudo "$(command -v nanonet)" up topology.yaml --no-repl
```

Need rootless mode? Run `nanonet --rootless up topology.yaml` on a kernel with
unprivileged user and network namespaces enabled.

## Requirements

- Linux with network namespaces, veth, bridges, `netem` and `htb`
- Rust 1.85+ (edition 2024) for building from source
- `CAP_NET_ADMIN` and `CAP_SYS_ADMIN` (or `--rootless`)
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

Editor/CI validation schema:
[`schema/nanonet-topology.schema.json`](schema/nanonet-topology.schema.json).

## License

MIT — see [LICENSE](LICENSE).
