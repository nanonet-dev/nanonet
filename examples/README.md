# Examples

Run these from the root of the repository. They need nanonet
[installed](../docs/getting-started.md#install); for the Rust programs, see
[`rust/`](rust).

## Topologies

| File | What it shows | Needs |
|---|---|---|
| [`topology.yaml`](topology.yaml) | Three hosts on two Linux bridges, with one shaped link | |
| [`ipv6_arp.yaml`](ipv6_arp.yaml) | Automatic IPv6 addresses and static ARP/NDP entries | |
| [`nat.yaml`](nat.yaml) | A NAT gateway connected to the first switch | `iptables` or `nft` for Internet access |
| [`openvswitch.yaml`](openvswitch.yaml) | An Open vSwitch switch, with or without a controller | Open vSwitch |
| [`router_ovs_vlan.yaml`](router_ovs_vlan.yaml) | A forwarding host, and VLANs on Open vSwitch | Open vSwitch |

Open one in the interactive shell, or just test it:

```bash
sudo nanonet up examples/topology.yaml
sudo nanonet up examples/topology.yaml --test pingall
```

The hosts in `router_ovs_vlan.yaml` cannot ping each other as it is: `h1` is on a
trunk port, so it would need its own VLAN interface (`h1 ip link add ... type vlan`).

## Scenarios

A scenario changes a running topology on a schedule and then checks the result.

| File | Topology | What it shows | Needs |
|---|---|---|---|
| [`scenario.yaml`](scenario.yaml) | `topology.yaml` | Take a link down and up, add delay, capture packets | `tcpdump` |
| [`openflow_scenario.yaml`](openflow_scenario.yaml) | `openvswitch.yaml` | Add and delete OpenFlow flows | Open vSwitch |

```bash
sudo nanonet run examples/topology.yaml --scenario examples/scenario.yaml
```

## Rust programs

[`rust/`](rust) has small programs that use the `nanonet` library: a quickstart,
changing links at runtime, a router and an HTTP server.

## Without root

Examples that do not need Open vSwitch also run with `--rootless`, where the system
allows it, but `nat.yaml` then has no Internet access:

```bash
nanonet --rootless up examples/topology.yaml
```

## Learn more

- [YAML reference](../docs/yaml-reference.md)
- [Experiments](../docs/experiments.md)
- [Rust library](../docs/library.md)
