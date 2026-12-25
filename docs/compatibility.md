# Compatibility

What nanonet supports, for readers who know Mininet or want to check for a feature.
The [limitations](#limitations) are at the end.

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
| Custom Python `Topo` subclasses | Not implemented | Use the Rust API or YAML topology files |

## Nodes

| Feature | Status | Notes |
|---|---|---|
| Host network namespaces | Supported | Persistent netns in `/run/netns` |
| Host IP / CIDR / subnet mask | Supported | IPv4 and explicit IPv6 |
| IPv6 auto-allocation | Supported | `ipbase6` |
| Host gateway / default route | Supported | `gateway` field / `add_default_route` |
| Host forwarding / router mode | Supported | `forwarding: true` enables IPv4/IPv6 forwarding in the namespace |
| Host MAC | Supported | Per-host `mac` field; `--mac` sequential policy |
| Static ARP/NDP | Supported | `--arp` / `with_static_arp(true)` |
| Host commands / shell | Supported | `/bin/sh -c`, `setns` |
| Node names in host commands | Supported | `h1 ping h2`; private `/etc/hosts` per command |
| Background commands, output polling | Supported | `sendCmd`, `pollOutput`, `wait` |
| Host `popen` | Supported | Rust `Host::spawn_program` |
| Host CPU limits | Supported | `cpu` field; needs cgroup v2 and root or a delegated cgroup. CPU pinning is not implemented |
| `privateDirs` / host mounts | Not implemented | |
| Linux bridge switch | Supported | Default backend |
| Open vSwitch switch | Supported | Native OVSDB JSON-RPC |
| OVS fail mode / STP / controller | Supported | Via OVSDB and the shell |
| OVS VLAN/tag/trunk configuration | Supported | YAML `vlan` / `vlan_trunks`, `ovs::set_port_vlan`, shell `ovs-vsctl set port` |
| Controllers (standalone/none/remote) | Supported | Fail mode standalone/secure |
| Stable datapath IDs | Supported | From the switch name or YAML `dpid` |
| Spawned external controller process | Supported | Readiness probe + teardown |
| OpenFlow flow control | Supported | `dpctl` and `ovs-ofctl` in the shell, scenario steps, `Switch` methods in Rust; requires `ovs-ofctl` |
| Stable OpenFlow port numbers | Supported | `<switch>-eth<n>` is port `n` |

## Links and traffic control

| Feature | Status | Notes |
|---|---|---|
| veth link pairs | Supported | `<node>-eth<port>` naming |
| Bandwidth | Supported | HTB class rate (`bw` Mbps) |
| Delay / jitter | Supported | 64-bit nanosecond attributes |
| Loss / corrupt / reorder / duplicate | Supported | Percentage values |
| Queue limit | Supported | `max_queue_size` |
| Offload control | Supported | GSO/TSO/GRO disabled on link interfaces via ethtool ioctl |
| Runtime link up/down | Supported | `link n1 n2 up\|down` |
| Runtime link reconfiguration / clear | Supported | `link n1 n2 key=value,...` / `clear` |
| Per-direction asymmetric shaping | Supported | `reverse` map in YAML / `rev_*` keys / `set_link_params_directional` |
| HTB shaping | Supported | Root HTB qdisc + leaf class, netem leaf under the class |

## Addressing, NAT and lifecycle

| Feature | Status | Notes |
|---|---|---|
| IPv4 auto-allocation (`ipbase`) | Supported | `--ipbase` |
| Prefix length override | Supported | `--prefixlen` |
| Duplicate IP detection | Supported | Build-time error |
| NAT gateway (`--nat`) | Partial | Native `nat0`, veth, routes, forwarding; masquerade requires optional `iptables`/`nft` |
| Crash recovery state + `clean` | Supported | `/run/nanonet`, PID start-time validation |
| Namespace process cleanup on teardown | Supported | Kills processes in host netns |
| Clean teardown on signals | Supported | SIGTERM; SIGINT only with non-terminal input |
| Ctrl-C stops the current shell command | Supported | Topology and background commands keep running |
| Library Ctrl-C/SIGKILL leftovers | Supported via `nanonet clean` | Provisional state written before deploy |

## CLI and shell

| Feature | Status | Notes |
|---|---|---|
| `up`, `validate`, `exec`, `list`, `clean`, `run`, `serve`, `doctor`, `upgrade`, `uninstall` | Supported | |
| `--topo`, `--switch`, `--controller` | Supported | See the [CLI reference](cli.md) |
| `--mac`, `--arp`, `--nat`, `--prefixlen`, `--link`, `--noecho`, `--xterm` | Supported | |
| `--test pingall`, `pingpair`, `iperf` | Supported | |
| `nodes`, `net`, `dump`, `links`, `intfs`, `ports` | Supported | |
| `pingall`, `pingallfull`, `pingpair` | Supported | |
| `iperf`, `iperfudp` | Supported | Uses `iperf` or falls back to `iperf3` |
| `sendCmd`, `pollOutput`, `wait` | Supported | |
| Host shell in the same terminal | Supported | `h1 bash` |
| `xterm`, `gterm` | Supported | Requires `xterm` |
| `tcpdump` | Supported | Requires `tcpdump` |
| `waitListening` | Supported | Uses bash `/dev/tcp` probe |
| `ovs-vsctl` subset | Supported | OVSDB-backed, no subprocess |
| `dpctl show/dump-ports` | Supported | OVSDB-backed |
| `dpctl dump-flows/add-flow/del-flows`, `ovs-ofctl` | Supported | Uses `ovs-ofctl` |
| `source`, `sh`, `time`, `noecho`, `exit` | Supported | |
| `miniedit` GUI | Not implemented | |
| Wireless / radio emulation | Not implemented | Out of scope for this repository |

## Limitations

- nanonet is early beta software; the Rust API and YAML fields may change
  between releases.
- `cd` and shell variables do not persist between host commands. Open a shell
  with `h1 bash` to keep them.
- Without `iptables` or `nft`, `--nat` cannot masquerade; the gateway still
  routes to networks reachable from the root namespace.
- With `--rootless`, `nanonet exec`, the system's Open vSwitch and Internet access
  through NAT are not available. See [Rootless mode](operations.md#rootless-mode).
