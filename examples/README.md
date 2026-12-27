# Examples

Run these from the root of the repository. They need nanonet
[installed](../docs/getting-started.md#install); for the Rust programs, see
[`rust/`](rust).

## Topologies

| File | What it shows | Needs |
|---|---|---|
| [`basic.yaml`](topologies/basic.yaml) | Three hosts on two Linux bridges, with one shaped link | |
| [`dual-stack.yaml`](topologies/dual-stack.yaml) | Automatic IPv6 addresses and static ARP/NDP entries | |
| [`nat.yaml`](topologies/nat.yaml) | A NAT gateway connected to the first switch | `iptables` or `nft` for Internet access |
| [`openvswitch.yaml`](topologies/openvswitch.yaml) | An Open vSwitch switch, with or without a controller | Open vSwitch |
| [`openvswitch-vlan.yaml`](topologies/openvswitch-vlan.yaml) | VLAN access and trunk ports, and a forwarding host | Open vSwitch |

Open one in the interactive shell, or just test it:

```bash
sudo nanonet up examples/topologies/basic.yaml
sudo nanonet up examples/topologies/basic.yaml --test pingall
```

The hosts in `openvswitch-vlan.yaml` cannot ping each other as it is: `h1` is on a
trunk port, so it would need its own VLAN interface (`h1 ip link add ... type vlan`).

## Scenarios

A scenario changes a running topology on a schedule and then checks the result.

| File | Topology | What it shows | Needs |
|---|---|---|---|
| [`link-impairment.yaml`](scenarios/link-impairment.yaml) | `basic.yaml` | Take a link down and up, add delay, capture packets | `tcpdump` |
| [`openflow.yaml`](scenarios/openflow.yaml) | `openvswitch.yaml` | Add and delete OpenFlow flows | Open vSwitch |

```bash
sudo nanonet run examples/topologies/basic.yaml --scenario examples/scenarios/link-impairment.yaml
```

## Rust programs

[`rust/`](rust) has small programs that use the `nanonet` library: a quickstart,
changing links at runtime, a router and an HTTP server.

## Without root

Examples that do not need Open vSwitch also run with `--rootless`, where the system
allows it, but `nat.yaml` then has no Internet access:

```bash
nanonet --rootless up examples/topologies/basic.yaml
```

## Learn more

- [YAML reference](../docs/yaml-reference.md)
- [Experiments](../docs/experiments.md)
- [Rust library](../docs/library.md)
