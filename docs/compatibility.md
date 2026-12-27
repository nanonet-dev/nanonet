# Compatibility

What to expect if you know Mininet, and what nanonet does not do.

## Coming from Mininet

The concepts are the same: hosts are network namespaces, switches are bridges and links
are veth pairs. Topologies are written in [YAML](yaml-reference.md) or
[Rust](library.md) instead of Python.

### Command line

| Mininet | nanonet |
|---|---|
| `mn --topo tree,2,2` | `nanonet up --topo tree,2,2` |
| `mn --custom topo.py --topo mytopo` | `nanonet up topology.yaml` |
| `mn --test pingall` | `nanonet up --topo single,2 --test pingall` |
| `mn --link tc,bw=10,delay=5ms` | `nanonet up --topo single,2 --link bw=10,delay=5ms` |
| `mn --switch ovsk` | `nanonet up --topo single,2 --switch ovs` |
| `mn --controller remote,ip=...` | `nanonet up --topo single,2 --switch ovs --controller remote,ip=...,port=...` |
| `mn --mac --arp --nat` | The same options of `nanonet up` |
| `mn -c` | `nanonet clean` |

In the shell, `nodes`, `net`, `dump`, `links`, `pingall`, `iperf`, `xterm`, `dpctl`,
`link s1 h1 down` and `h1 ping h2` work as you would expect.
[`nanonet up`](cli.md#nanonet-up) and the [interactive shell](cli.md#interactive-shell)
list everything.

### Python API

| Mininet | nanonet in Rust |
|---|---|
| `Topo` subclass | `Topology` builder |
| `net.start()` and `net.stop()` | `Runtime::deploy(topology)`, and dropping the `Runtime` |
| `h1.cmd('...')` | `host.output_shell("...")` |
| `h1.popen('...')` | `host.spawn_shell("...")` or `host.spawn_program(...)` |
| `net.pingAll()` | `runtime.ping_all(2)` |
| `net.iperf((h1, h2))` | `runtime.iperf_pair("h1", "h2", 5)` |
| `net.configLinkStatus('h1', 's1', 'down')` | `runtime.set_link_state("h1", "s1", false)` |
| `TCLink(bw=10, delay='5ms')` | `LinkParams` |
| `CPULimitedHost` | `topology.set_host_cpu("h1", 0.5)` |

### What works differently

- **Switches are Linux bridges by default.** Open vSwitch, VLANs, OpenFlow and
  controllers need `--switch ovs` or `switch_type: OpenvSwitch`.
- **No controller is started by default.** Open vSwitch switches learn addresses by
  themselves until you set one.
- **Each host command runs in a new shell.** `cd` and variables do not carry over to
  the next command. Use `h1 bash` to work inside a host.
- **Delays are per direction**, as in Mininet: 5 ms on a link adds 10 ms to the
  round trip.

### Not available

- Python topologies and the shell's `py` command
- The MiniEdit graphical editor
- Private directories and mounts per host (`privateDirs`)
- Pinning hosts to CPU cores
- Wireless networks

## Limitations

- **Linux only**, with the kernel features listed in
  [Requirements](getting-started.md#requirements).
- **Beta:** the Rust API and the YAML format can change between releases.
- **YAML gives an address only to a host's first interface.** A router needs
  [one more step](yaml-reference.md#addressing).
- **Internet access through NAT** needs `iptables` or `nft`. Without them, `nat0` only
  reaches networks that have a route back.
- **Rootless labs** have no Internet access, cannot use the system's Open vSwitch and
  cannot be entered with `nanonet exec`. See
  [Rootless mode](operations.md#rootless-mode).
- **The machine is shared.** Labs use its CPUs, so a busy machine changes the results.
  See [Accuracy](measurement.md#accuracy).
