# YAML topology reference

Topologies can be described in YAML for `nanonet validate`, `nanonet up`,
`nanonet run` and `POST /labs`. A JSON Schema is available at
[`../schema/nanonet-topology.schema.json`](../schema/nanonet-topology.schema.json).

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
    ipv6: fd00:1::10
    gateway: 10.10.0.254
    mac: 02:00:00:00:00:01
    forwarding: false

  - name: h2
    type: Host
    subnet_mask: 24

  - name: r1
    type: Host
    ip: 10.10.0.2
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
    vlan_trunks: [10, 20]
```

## Top-level fields

| Field | Required | Description |
|---|---|---|
| `name` | No | Topology name (default `topology`) |
| `ipbase` | No | IPv4 CIDR for automatic host allocation (default `10.0.0.0/8`) |
| `ipbase6` | No | IPv6 CIDR for automatic host allocation |
| `arp` | No | Install static ARP/NDP entries for all host pairs (default `false`) |
| `nat` | No | Add a NAT gateway `nat0` connected to the first switch |
| `controller` | No | Controller spec: `none`, `default`, `remote,ip=...,port=...`, `cmd=...` |
| `nodes` | Yes | Host and switch definitions |
| `links` | No | Links between nodes |

## Node fields

| Field | Required | Description |
|---|---|---|
| `name` | Yes | Unique node name (letters, digits, `.`, `_`, `-`; max 64 chars) |
| `type` | No | `Host` or `Switch`; inferred if omitted (`switch_type` implies `Switch`) |
| `ip` | No | IPv4 or IPv6 address; CIDR suffix such as `10.0.0.1/24` overrides `subnet_mask` |
| `ipv6` | No | Explicit IPv6 address |
| `subnet_mask` | No | Prefix length (default `8`); also used for IPv6 when `ipv6` is set |
| `gateway` | No | Default gateway address installed in the host namespace |
| `mac` | No | Explicit MAC address for the first interface (e.g. `02:00:00:00:00:01`) |
| `forwarding` | No | Enable IPv4/IPv6 forwarding inside the namespace (router mode, default `false`) |
| `cpu` | Host only | CPU limit for all of the host's processes together, in CPUs: `0.5` is half of one CPU, `2` is two (default: unlimited). See [CPU limits](operations.md#cpu-limits) |
| `switch_type` | Switch only | `LinuxBridge` (default) or `OpenvSwitch` (aliases: `linux_bridge`, `openvswitch`, `ovs`) |
| `controller` | OVS only | Controller spec for this switch (`none`, `default`, `remote,...` or a target such as `tcp:127.0.0.1:6653`); overrides topology-level `controller` |
| `dpid` | OVS only | OpenFlow datapath ID: a number, `0x`-prefixed hex or 16 hex digits. See [Datapath IDs](cli.md#datapath-ids) |

Switch names are also kernel bridge names in the topology and are limited to 15
characters. Host interface names follow `<node>-eth<port>` and must fit the
15-character Linux interface limit.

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

### Direction semantics

A qdisc on an endpoint shapes traffic leaving that endpoint:

- top-level parameters shape `node_a -> node_b`;
- `reverse` parameters shape `node_b -> node_a` (fields omitted in `reverse`
  inherit the top-level value; omit `reverse` entirely for symmetric shaping).

Delay and jitter are one-way values per direction. A symmetric `delay: 5ms`
link installs 5 ms in each direction and yields roughly 10 ms RTT; a two-link
path yields roughly 20 ms RTT. See [Shaping & measurement](measurement.md).

Bandwidth uses an HTB root qdisc and leaf class; delay/jitter/loss/corrupt/
reorder/duplicate/queue limit use a netem leaf under the class. GSO/TSO/GRO
offloads are disabled on link interfaces.

### VLANs and forwarding

- `vlan` and `vlan_trunks` apply to the OVS switch endpoint of a link. They
  require an `OpenvSwitch` switch; Linux bridges reject them.
- `forwarding: true` writes `net.ipv4.ip_forward=1` and IPv6 `all.forwarding=1`
  inside the host namespace.

## Addressing

- Hosts without `ip` are allocated from `ipbase` in order, skipping addresses
  already assigned.
- Hosts without `ipv6` are allocated from `ipbase6` when configured.
- Duplicate IPv4/IPv6 addresses are rejected at build time.
- `/31` and `/32` ranges have no reserved network/broadcast addresses; smaller
  prefixes skip network and broadcast addresses.
- `--prefixlen` / `Topology::with_prefix_len` overrides host prefix lengths.
- `nat: true` allocates `nat0` from `ipbase`, attaches it to the first switch
  and sets missing host gateways to it.

## Validation

`nanonet validate file.yaml` reports errors without requiring root or touching
the kernel. Runtime `Runtime::deploy` also calls `Topology::build` validation.
Invalid ranges, unknown link parameters, `jitter`/`reorder` without `delay`,
zero bandwidth/queue limits, duplicate names/IPs and overlong interface names
produce clear errors instead of partial deployments.
