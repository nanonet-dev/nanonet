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
  <strong>A lightweight, high-performance network emulator written natively in Rust.</strong>
</p>

> **⚠️ Beta Notice:** This project is in early beta. Features are incomplete, APIs are unstable, and breaking changes will occur. Not recommended for production use.

**nanonet** is inspired by [Mininet](https://github.com/mininet/mininet)'s  approach to network emulation, bringing the same paradigm to a modern Rust-native implementation. Unlike traditional tools that rely on spawning external bash processes (like `ip netns exec`), **nanonet** interacts directly with the Linux kernel via native system calls (`nix`) and Netlink sockets (`rtnetlink`).

---

## Topology Concepts: What actually gets deployed?

When you define and deploy a network topology in **nanonet**, the tool translates your structural nodes into native Linux kernel primitives without any external virtualization overhead.

### Hosts (End Nodes)
In **nanonet**, a **Host** is a dedicated Linux **Network Namespace (`netns`)**. 
* **Isolation:** Each host gets its own completely isolated loopback interface, routing table, firewall rules (`iptables`/`nftables`), and network interfaces.
* **Execution:** Processes can be executed specifically inside this namespace context natively using the `setns` system call.

### Switches
A **Switch** acts as the central connecting hub for your hosts. Nanonet provisions a native **Linux bridge** in the root namespace. The bridge performs normal Layer 2 learning and forwarding; each switch port is a veth interface named after the switch and its port number (for example `s1-eth1`).

**Open vSwitch / SDN:** OVS is parsed by the YAML loader but is not implemented yet. Deploying a topology with an `OpenvSwitch` node returns an explicit "unsupported feature" error. Native OVSDB/OpenFlow support is on the roadmap.

### Links (The Pipes & Emulation)
To connect a Host to a Switch, **nanonet** provisions a local **Virtual Ethernet (`veth`) pair**.
* **Topology Wiring:** A `veth` pair acts like a physical patch cable consisting of exactly two connected virtual interfaces. **nanonet** leaves one end in the root namespace attached to the switch (Bridge/OVS) and moves the other end into the target Host's namespace.
* **Link Emulation via Traffic Control (`tc`):** Every link can be programmatically configured with specific performance characteristics. By natively manipulating the Linux kernel's **Traffic Control (`tc`)** subsystem and `netem` queuing disciplines, **nanonet** can emulate realistic network impairments directly on the interface, including:
  * **Bandwidth Shaping:** Limiting link speeds (e.g., restricting a link to 10 Mbps).
  * **Latency & Jitter:** Injecting fixed or variable propagation delays (e.g., adding a 50ms ± 5ms delay to simulate a WAN).
  * **Packet Loss:** Simulating dropped packets by percentage to test protocol resilience.
  * **Corruption & Reordering:** Testing edge-case network degradation natively at wire speed.

---

## Build and usage

```bash
# Rust 1.85+ (edition 2024)
cargo build --release

# Deployment requires root (CAP_NET_ADMIN + CAP_SYS_ADMIN)
sudo target/release/nanonet up examples/topology.yaml
```

`nanonet up` deploys the topology and opens a Mininet-style interactive shell:

```text
nanonet> nodes
nanonet> net
nanonet> h1 ping -c 3 10.0.0.2
nanonet> pingall
nanonet> link h1 s1 delay=50ms,loss=1
nanonet> link h1 s1 down
nanonet> link h1 s1 up
nanonet> exit
```

Other commands:

```bash
nanonet validate examples/topology.yaml   # parse and validate, no kernel changes
nanonet up topology.yaml --test pingall   # deploy, run a test, tear down
nanonet up topology.yaml --no-repl        # deploy/teardown smoke test
nanonet up topology.yaml --ipbase 10.42.0.0/16
nanonet exec h1 -- ip addr                # from another terminal
nanonet list                              # active and stale runs
nanonet clean                             # remove resources left by a crash
```

Hosts without an `ip` are allocated automatically from `ipbase` (default
`10.0.0.0/8`). Link parameters are applied on both endpoints with native
netem: `bw` (Mbps), `delay`, `jitter`, `loss`, `corrupt` and `reorder`.

All setup and teardown is done through `setns`/`mount` and rtnetlink. The
only external programs used are the workload commands the user asks to run
inside a host (for example `ping` or `iperf`), never `ip`, `tc` or `brctl`.

### Current limitations

- Linux bridges only; Open vSwitch is not implemented yet.
- IPv4 automatic addressing; explicit IPv6 addresses are accepted, but
  automatic IPv6 allocation is not implemented.
- Each host command runs on demand; there is no persistent per-host shell,
  so `cd` and shell variables do not survive between host commands.
- `<host>` commands are interpreted by `/bin/sh -c`, matching Mininet's
  command behavior inside the namespace.
- Routers/default routes are not configured yet; hosts receive connected
  routes from their address assignment.

---

## Project Structure

```text
nanonet/
├── assets/           # Design assets and project icons
├── crates/
│   ├── nanonet-core/ # Core network isolation logic (namespaces, veth, netlink)
│   └── nanonet-cli/  # Command-line interface and entry point
└── examples/         # Topology deployment examples
```

---

## License

This project is licensed under the MIT License:

```text
MIT License

Copyright (c) 2026 nanonet contributors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```
