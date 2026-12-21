# Mininet compatibility matrix

This document tracks parity between nanonet and Mininet.

## Topologies

| Feature | Status | Notes |
|---|---|---|
| YAML topology files | Supported | `name`, `ipbase`, `ipbase6`, `arp`, `nat`, `controller` |
| `single,n` | Supported | `--topo single,n` or `FromTemplate` |
| `reversed,n` | Supported | `--topo reversed,n` |
| `linear,k,n` | Supported | `--topo linear,k[,n]` |
| `tree,depth,fanout` | Supported | `--topo tree,depth,fanout` |
| `torus,rows,cols` | Supported | `--topo torus,rows,cols` |
| Custom Rust topologies | Supported | Use the `Topology` builder API |
| Custom Python `Topo` subclasses | Not implemented | This project is Rust/YAML/CLI-focused |

## Nodes

| Feature | Status | Notes |
|---|---|---|
| Host network namespaces | Supported | Persistent netns in `/run/netns` |
| Host IP / CIDR / subnet mask | Supported | IPv4 and explicit IPv6 |
| IPv6 auto-allocation | Supported | `ipbase6` |
| Host gateway / default route | Supported | `gateway` field / `add_default_route` |
| Host MAC | Supported | Per-host `mac` field; `--mac` sequential policy |
| Static ARP/NDP | Supported | `--arp` / `with_static_arp(true)` |
| Host commands / shell | Supported | `/bin/sh -c`, `setns` |
| Background commands, output polling | Supported | `sendCmd`, `pollOutput`, `wait` |
| Host `popen` | Supported | Rust `Host::spawn_program` |
| Host CPU limits (`CPULimitedHost`) | Not implemented | |
| `privateDirs` / host mounts | Not implemented | |
| Linux bridge switch | Supported | Default backend |
| Open vSwitch switch | Supported | Native OVSDB JSON-RPC |
| OVS fail mode / STP / controller | Supported | via OVSDB and REPL |
| OVS VLAN/tag/trunk configuration | Not implemented | |
| Controllers (standalone/none/remote) | Supported | Fail mode standalone/secure |
| Spawned external controller process | Supported | Readiness probe + teardown |
| OpenFlow flow control (`ovs-ofctl`, `dpctl dump-flows`) | Not implemented | `dpctl show/dump-ports` covers bridge info |

## Links and traffic control

| Feature | Status | Notes |
|---|---|---|
| veth link pairs | Supported | `<node>-eth<port>` naming |
| Bandwidth | Supported | netem rate (`bw` Mbps) |
| Delay / jitter | Supported | 64-bit nanosecond attributes |
| Loss / corrupt / reorder | Supported | Percentage values |
| Queue limit | Supported | `max_queue_size` |
| Runtime link up/down | Supported | `link n1 n2 up\|down` |
| Runtime link reconfiguration / clear | Supported | `link n1 n2 key=value,...` / `clear` |
| Per-direction asymmetric shaping | Not implemented | Params apply to both endpoints |
| HTB/TBF classes | Not implemented | netem rate is used instead |

## Addressing, NAT and lifecycle

| Feature | Status | Notes |
|---|---|---|
| IPv4 auto-allocation (`ipbase`) | Supported | `--ipbase` |
| Prefix length override | Supported | `--prefixlen` |
| Duplicate IP detection | Supported | Build-time error |
| NAT gateway (`--nat`) | Partial | Native `nat0`, veth, routes, forwarding; masquerade requires optional `iptables`/`nft` |
| Crash recovery state + `clean` | Supported | `/run/nanonet`, PID start-time validation |
| Namespace process cleanup on teardown | Supported | Kills processes in host netns |
| SIGINT/SIGTERM graceful REPL teardown | Supported | CLI signal handler |
| Library Ctrl-C/SIGKILL leftovers | Supported via `nanonet clean` | Provisional state written before deploy |

## CLI and REPL

| Feature | Status | Notes |
|---|---|---|
| `up`, `validate`, `exec`, `list`, `clean` | Supported | |
| CLI `--topo`, `--switch`, `--controller`, `--macro`-style flags | Supported | See README CLI reference |
| `--mac`, `--arp`, `--nat`, `--prefixlen`, `--link`, `--clean`, `--noecho`, `--xterm` | Supported | |
| `--test pingall`, `pingpair`, `iperf` | Supported | |
| `nodes`, `net`, `dump`, `links`, `intfs`, `ports` | Supported | |
| `pingall`, `pingallfull`, `pingpair` | Supported | |
| `iperf`, `iperfudp` | Supported | Uses `iperf` or falls back to `iperf3` |
| `sendCmd`, `pollOutput`, `wait` | Supported | |
| `xterm`, `gterm` | Supported | Requires `xterm` |
| `tcpdump` | Supported | Requires `tcpdump` |
| `waitListening` | Supported | Uses bash `/dev/tcp` probe |
| `ovs-vsctl` subset | Supported | OVSDB-backed, no subprocess |
| `dpctl show/dump-ports` | Supported | OVSDB-backed |
| `source`, `sh`, `time`, `noecho`, `exit` | Supported | |
| Python REPL (`py`, `px`) | Not implemented | Use the Rust API or YAML topologies |
| Python API compatibility layer | Not implemented | This project is Rust/YAML/CLI-focused |
| `miniedit` GUI | Not implemented | |
| Wireless / mininet-wifi | Not implemented | Out of scope for this repository |
