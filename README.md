<p align="center">
  <img src="assets/nanonet.svg" alt="nanonet logo" width="120" height="120">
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

**nanonet** is inspired by [Mininet](https://github.com/mininet/mininet)'s  approach to network emulation, bringing the same paradigm to a modern Rust-native implementation. Unlike traditional tools that rely on spawning external bash processes (like `ip netns exec`), **nanonet** interacts directly with the Linux kernel via native system calls (`nix`) and Netlink sockets (`rtnetlink`).

---

## Topology Concepts: What actually gets deployed?

When you define and deploy a network topology in **nanonet**, the tool translates your structural nodes into native Linux kernel primitives without any external virtualization overhead.

### Hosts (End Nodes)
In **nanonet**, a **Host** is a dedicated Linux **Network Namespace (`netns`)**. 
* **Isolation:** Each host gets its own completely isolated loopback interface, routing table, firewall rules (`iptables`/`nftables`), and network interfaces.
* **Execution:** Processes can be executed specifically inside this namespace context natively using the `setns` system call.

### Switches
A **Switch** acts as the central connecting hub for your hosts. Depending on your configuration, **nanonet** provisions one of two types of virtual switches:

1. **Standard Mode (Linux Bridge):** By default, nodes are deployed as native Linux Bridges. These operate as traditional, unmanaged Layer 2 hardware switches, automatically learning MAC addresses and forwarding traffic locally.
   
2. **SDN Mode (Open vSwitch / OVS):** When an external **Software-Defined Networking (SDN)** controller is configured, **nanonet** provisions an **Open vSwitch (OVS)** instance instead of a standard bridge.
   * **Data Plane Separation:** The OVS switch acts purely as the data plane, stripping away independent forwarding logic.
   * **OpenFlow Protocol:** It exposes a native OpenFlow interface to communicate directly with your external SDN controller (e.g., via TCP port 6633 or 6653).
   * **Centralized Control:** The external controller acts as the centralized brain, dynamically injecting forwarding rules (flow entries) into the OVS instance to manage network routing, slicing, or custom traffic engineering programmatically.

### Links (The Pipes & Emulation)
To connect a Host to a Switch, **nanonet** provisions a local **Virtual Ethernet (`veth`) pair**.
* **Topology Wiring:** A `veth` pair acts like a physical patch cable consisting of exactly two connected virtual interfaces. **nanonet** leaves one end in the root namespace attached to the switch (Bridge/OVS) and moves the other end into the target Host's namespace.
* **Link Emulation via Traffic Control (`tc`):** Every link can be programmatically configured with specific performance characteristics. By natively manipulating the Linux kernel's **Traffic Control (`tc`)** subsystem and `netem` queuing disciplines, **nanonet** can emulate realistic network impairments directly on the interface, including:
  * **Bandwidth Shaping:** Limiting link speeds (e.g., restricting a link to 10 Mbps).
  * **Latency & Jitter:** Injecting fixed or variable propagation delays (e.g., adding a 50ms ± 5ms delay to simulate a WAN).
  * **Packet Loss:** Simulating dropped packets by percentage to test protocol resilience.
  * **Corruption & Reordering:** Testing edge-case network degradation natively at wire speed.

---

## Key Features

* **Native Kernel Interaction (No Bash Spawning):**
  Traditional emulators rely heavy-handedly on spawning external shell processes like `ip netns exec` or `ovs-vsctl`. **nanonet** talks directly to the Linux kernel using native `rtnetlink` sockets and `nix` system calls, removing process-forking overhead completely.

* **Architecture Built for Speed:**
  By leveraging Rust's safety and zero-cost abstractions, network topology provisioning, interface bridging, and namespace context switching happen directly within the execution thread at native binary speed.

* **Decoupled & Testable Ecosystem:**
  The project is split cleanly down the middle. `nanonet-core` is a pure, embeddable Rust library for systems engineers, while `nanonet-cli` provides an ergonomic, fast user interface.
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

## Getting Started

### Prerequisites

Since **nanonet** manipulates Linux network namespaces natively, you will need a Linux environment and root/sudo privileges to run the core operations.

### Building the Project

Clone the repository and build the entire workspace:

```bash
cargo build
```

### Running the CLI

```bash
cargo run -p nanonet-cli
```

### Running Examples

To deploy a sample topology, execute the built-in examples:

```bash
cargo run -p nanonet-core --example deploy_topology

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
