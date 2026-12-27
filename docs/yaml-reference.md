# YAML topology reference

Topologies can be described in YAML for `nanonet validate`, `nanonet up`,
`nanonet run` and the [HTTP daemon](daemon.md). Your editor can check them as you
type; see [Editor support](#editor-support).

Unknown fields are errors, so a typo such as `dealy` cannot silently change an
experiment. The same goes for fields that do not apply, such as `cpu` on a
switch. Up to version 0.1.4 both were ignored.

## Complete example

```yaml
name: branch-office
ipbase: 10.10.0.0/16
ipbase6: fd00:1::/64
arp: true
nat: false
controller: default

nodes:
  - name: h1
    type: Host
    ip: 10.10.0.1
    subnet_mask: 24
    gateway: 10.10.0.2
    mac: 02:00:00:00:00:01
    cpu: 0.5

  - name: h2
    type: Host
    subnet_mask: 24

  - name: r1
    type: Host
    ip: 10.10.0.2/24
    forwarding: true

  - name: s1
    type: Switch
    switch_type: OpenvSwitch
    controller: remote,ip=127.0.0.1,port=6653
    dpid: 1

links:
  - node_a: h1
    node_b: s1
    bw: 10
    delay: 5ms
    jitter: 1ms
    loss: 1
    corrupt: 0.1
    reorder: 2
    duplicate: 0.5
    max_queue_size: 100
    vlan: 10
    reverse:
      bw: 2
      delay: 25ms
      loss: 0.5

  - node_a: h2
    node_b: s1
    vlan: 10

  - node_a: r1
    node_b: s1
    vlan_trunks: [10, 20]
```

This shows as many fields as possible; most topologies need only a few. For a
minimal one, see [Getting started](getting-started.md#create-a-topology).

## Top-level fields

| Field | Required | Description |
|---|---|---|
| `name` | No | Topology name (default `topology`) |
| `ipbase` | No | IPv4 CIDR for automatic host allocation (default `10.0.0.0/8`) |
| `ipbase6` | No | IPv6 CIDR for automatic host allocation |
| `arp` | No | Install static ARP/NDP entries for all host pairs (default `false`) |
| `nat` | No | Add a NAT gateway `nat0` connected to the first switch (default `false`) |
| `controller` | No | [Controller](cli.md#controller-specifications) for all Open vSwitch switches |
| `nodes` | Yes | Host and switch definitions |
| `links` | No | Links between nodes |

## Node fields

| Field | Required | Description |
|---|---|---|
| `name` | Yes | Unique node name (letters, digits, `.`, `_`, `-`; max 64 chars) |
| `type` | No | `Host` or `Switch`; inferred if omitted (`switch_type` implies `Switch`) |
| `ip` | No | IPv4 or IPv6 address; CIDR suffix such as `10.0.0.1/24` overrides `subnet_mask` |
| `ipv6` | No | IPv6 address, without a prefix length |
| `subnet_mask` | No | Prefix length (default `8`). If set, it also applies to an explicit `ipv6`, which otherwise uses `64` |
| `gateway` | No | Default gateway address installed in the host namespace |
| `mac` | No | Explicit MAC address for the first interface (e.g. `02:00:00:00:00:01`) |
| `forwarding` | No | Enable IPv4/IPv6 forwarding inside the namespace (router mode, default `false`) |
| `cpu` | Host only | CPU limit for all of the host's processes together, in CPUs: `0.5` is half of one CPU, `2` is two (default: unlimited). See [CPU limits](operations.md#cpu-limits) |
| `switch_type` | Switch only | `LinuxBridge` (default) or `OpenvSwitch` (aliases: `linux_bridge`, `openvswitch`, `ovs`) |
| `controller` | OVS only | [Controller](cli.md#controller-specifications) for this switch, or a target such as `tcp:127.0.0.1:6653`; overrides the topology-level one |
| `dpid` | OVS only | OpenFlow datapath ID: a number, `0x`-prefixed hex or 16 hex digits. See [Datapath IDs](cli.md#datapath-ids) |

Interfaces are named `<node>-eth<port>`, counting from 0 on hosts and from 1 on
switches, in the order of `links`. Linux limits these names to 15 characters, so
keep node names to 10 or fewer.

## Link fields

| Field | Required | Description |
|---|---|---|
| `node_a` / `a` | Yes | First endpoint |
| `node_b` / `b` | Yes | Second endpoint |
| `bw` / `bandwidth` | No | Bandwidth in Mbps |
| `delay` | No | One-way delay, e.g. `5ms`, `250us`, `1s` |
| `jitter` | No | Delay variation; requires `delay` |
| `loss` | No | Packet loss percentage (0-100) |
| `corrupt` | No | Packet corruption percentage (0-100) |
| `duplicate` / `dup` | No | Packet duplication percentage (0-100) |
| `reorder` | No | Packet reordering percentage (0-100); requires `delay` |
| `max_queue_size` | No | Queue limit in packets (default `1000`) |
| `reverse` | No | Map of any of `bw`, `bandwidth`, `delay`, `jitter`, `loss`, `corrupt`, `reorder`, `duplicate`, `dup`, `max_queue_size` overriding `node_b -> node_a` |
| `vlan` | No | OVS access VLAN tag (0-4095) on the switch endpoint |
| `vlan_trunks` | No | OVS trunk VLAN list on the switch endpoint (integers 0-4095) |

### Direction

Parameters apply in both directions, so `delay: 5ms` adds about 10 ms to the
round-trip time. Fields in `reverse` replace them from `node_b` to `node_a`. See
[Link shaping](measurement.md).

### VLANs

- `vlan` and `vlan_trunks` apply to the switch port of a link between a host and
  an `OpenvSwitch` switch. On any other link they are an error.
- Links between `OpenvSwitch` switches carry all VLANs, tagged.

[`openvswitch-vlan.yaml`](../examples/topologies/openvswitch-vlan.yaml) is a complete
example.

## Addressing

- Hosts without `ip` are allocated from `ipbase` in order, skipping addresses
  already assigned.
- Hosts without `ipv6` are allocated from `ipbase6` when configured, with its
  prefix length.
- `ip` and the other addresses go on the host's first interface. Further
  interfaces, as on a router, have none: add them with `<host> ip addr add` in the
  shell or `Host::add_address_to_interface` in [Rust](library.md).
- Duplicate IPv4/IPv6 addresses are rejected at build time.
- Allocation skips the network and broadcast addresses, except in `/31` and `/32`
  ranges.
- `--prefixlen` / `Topology::with_prefix_len` overrides host prefix lengths.
- `nat: true` allocates `nat0` from `ipbase`, attaches it to the first switch
  and sets missing host gateways to it.

## Validation

`nanonet validate topology.yaml` reports errors without root and without changing
anything. Deploying runs the same checks first, so an invalid topology is never
partly deployed.

## Editor support

[`schema/nanonet-topology.schema.json`](../schema/nanonet-topology.schema.json)
gives editors completion and error checking for topology files. With the YAML
language server, used by VS Code and others, add this as the first line of a file:

```yaml
# yaml-language-server: $schema=https://raw.githubusercontent.com/nanonet-dev/nanonet/main/schema/nanonet-topology.schema.json
```

The schema does not catch everything: `nanonet validate` has the final word.
