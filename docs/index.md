# nanonet documentation

nanonet is a native Linux network emulator written in Rust. Hosts are
persistent network namespaces, switches are Linux bridges or Open vSwitch
bridges, and links are veth pairs shaped with native rtnetlink qdiscs.

## Start here

- [Getting started](getting-started.md) — install, validate, deploy and explore a
  first topology, plus templates and one-shot tests.
- [YAML reference](yaml-reference.md) — complete topology file schema: hosts,
  switches, links, addressing, VLANs, forwarding and shaping.
- [CLI & shell reference](cli.md) — all commands, `up` options, templates,
  link parameter specs and interactive shell commands.
- [Rust library guide](library.md) — build and control topologies from Rust code.

## Experiments and automation

- [Experiments & scenarios](experiments.md) — timed scenarios, assertions,
  captures and reproducible artifact directories.
- [HTTP daemon API](daemon.md) — JSON API for remote lab lifecycle, exec, link
  changes, scenarios and artifacts.
- [Operations & packaging](operations.md) — rootless user-namespace mode,
  container image, systemd unit, editor schema and CI.
- [Benchmarks & isolation](benchmarks.md) — deployment benchmarking and
  concurrent lab naming/isolation.

## Reference and internals

- [Architecture](architecture.md) — concepts, layers, deployment lifecycle,
  namespace safety, traffic control, OVSDB and native invariants.
- [Shaping & measurement](measurement.md) — qdisc direction semantics,
  asymmetric links and accuracy tests.
- [Compatibility](compatibility.md) — supported features and current
  limitations.
- [Troubleshooting](troubleshooting.md) — common errors and fixes.
- [Development](development.md) — test commands, environment overrides,
  publishing and project layout.

## Examples

Complete runnable files live in [`../examples`](../examples):

| File | Purpose |
|---|---|
| [`topology.yaml`](../examples/topology.yaml) | Linux bridges with shaped and unshaped links |
| [`openvswitch.yaml`](../examples/openvswitch.yaml) | Open vSwitch with a controller |
| [`ipv6_arp.yaml`](../examples/ipv6_arp.yaml) | IPv6 auto-addressing, sequential MACs and static ARP |
| [`nat.yaml`](../examples/nat.yaml) | NAT gateway connected to the first switch |
| [`router_ovs_vlan.yaml`](../examples/router_ovs_vlan.yaml) | Router forwarding and OVS VLAN tag/trunks |
| [`scenario.yaml`](../examples/scenario.yaml) | Timed scenario with checks and packet capture |
| [`openflow_scenario.yaml`](../examples/openflow_scenario.yaml) | Scenario that adds and deletes OpenFlow flows |

A starting point for Rust code is
[`example1.rs`](../crates/nanonet-core/examples/example1.rs).

The JSON Schema for topology files is at
[`../schema/nanonet-topology.schema.json`](../schema/nanonet-topology.schema.json).
