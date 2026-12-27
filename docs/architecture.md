# Architecture

How nanonet works inside, for contributors and for anyone who wants to know what it
does to their machine. To use nanonet, start with
[Getting started](getting-started.md).

## Overview

A nanonet network is made of standard Linux parts:

| In the topology | On the machine |
|---|---|
| Host | A network namespace, with its own interfaces, routes and firewall |
| Switch | A Linux bridge or an Open vSwitch bridge, in the root namespace |
| Link | A veth pair: two connected virtual interfaces |
| Link conditions | HTB and netem queueing disciplines (qdiscs) on both ends |
| NAT gateway | A namespace `nat0` with an extra link to the root namespace |

Hosts share the machine's files, users and processes. Only their network and
`/etc/hosts` are separate.

nanonet talks to the kernel through netlink and to Open vSwitch through its database
protocol, OVSDB. It does not run `ip`, `tc`, `brctl` or `ovs-vsctl`. The only programs
it starts are:

- the ones you ask for: host commands, `ping`, `iperf`, `tcpdump`, `xterm` and
  controllers;
- `ovs-ofctl`, for OpenFlow flows;
- `iptables` or `nft`, for NAT masquerading.

## Deployment

1. **Validate** the topology and assign missing addresses. With NAT, add `nat0`.
2. **Save a provisional state file**, so that `nanonet clean` can recover from a crash
   at any later point.
3. **Start the controller**, if nanonet has to run one, and wait for its port.
4. **Create a namespace** for each host and a **bridge** for each switch.
5. **Create the links.** Each veth pair starts with a temporary name in the root
   namespace. Host ends move into their namespace and are renamed to
   `<host>-eth<n>`; switch ends are attached to their bridge. Then nanonet sets MAC
   addresses, link conditions and VLANs.
6. **Configure the hosts** in parallel: loopback, addresses, gateway and forwarding,
   then static ARP/NDP entries if requested.
7. **Set up NAT**, if enabled.
8. **Save the final state file.**

Teardown removes links and NAT, kills processes left in the hosts, deletes the
namespaces and bridges, stops the controller and removes the state file. It runs when
`Runtime` is dropped, so a deployment that fails halfway is cleaned up too. Running it
twice is safe.

## Source layout

In `crates/nanonet-core/src`, published as the `nanonet` library:

| File | Contents |
|---|---|
| `topology.rs` | The `Topology` builder, YAML parsing, validation and address allocation |
| `topology/templates.rs` | `single`, `reversed`, `linear`, `tree` and `torus` |
| `config.rs` | Host, switch, link and controller settings |
| `experiment.rs` | Scenario steps and checks |
| `runtime/mod.rs` | `Runtime`: deployment, teardown, measurements and artifacts |
| `runtime/namespace.rs` | Creating and deleting network namespaces |
| `runtime/netlink.rs` | Interfaces, addresses, routes, neighbours and qdiscs |
| `runtime/tc.rs` | Encoding of netem and HTB options |
| `runtime/lab.rs` | Per-lab directories and interface name prefixes |
| `runtime/host.rs` | Host setup, commands, ping and counters |
| `runtime/hosts.rs` | The `/etc/hosts` that makes node names resolve |
| `runtime/exec.rs` | Running a command in a host, for `nanonet exec` |
| `runtime/cgroup.rs` | CPU limits |
| `runtime/link.rs` | Deployed links, MAC addresses and interface name checks |
| `runtime/switch.rs` | `Switch`, for both kinds of bridge |
| `runtime/ovs.rs` | The OVSDB client, and `ovs-ofctl` for flows |
| `runtime/controller.rs` | Controllers started by nanonet |
| `runtime/nat.rs` | The NAT gateway |
| `runtime/state.rs` | State files and crash recovery |

`crates/nanonet-cli/src` has the `nanonet` command: `main.rs` for the commands,
`repl.rs` for the interactive shell, `daemon.rs` for the HTTP API and `update.rs` for
`upgrade` and `uninstall`.

## Details

### Namespaces and threads

A namespace normally disappears with its last process. To keep it, nanonet does what
`ip netns add` does: a short-lived child process creates the namespace and bind-mounts
`/proc/self/ns/net` onto a file in the namespace directory. That directory is a shared
mount, so that the files can be removed later.

`setns`, which enters a namespace, only affects the calling thread. nanonet enters a
host's namespace just long enough to open a netlink socket there. The socket stays bound
to that namespace after the thread leaves, and is reused for the whole deployment.
This is also what lets hosts be configured in parallel.

Commands enter the namespace between `fork` and `exec`, so nanonet itself never moves.
Each command also gets a private mount namespace in which `/etc/hosts` lists the
topology's nodes.

### Traffic control encoding

Each end of a link shapes the traffic leaving it, which is why the two directions can
[differ](measurement.md#direction).

- **Without a bandwidth limit**, the interface has a root `netem` qdisc. Its options
  are a `struct tc_netem_qopt`, with the queue limit and duplication, followed by
  attributes for 64-bit delay and jitter, reordering and corruption.
- **With a bandwidth limit**, the root is an `htb` qdisc with a single class, whose
  rate and ceiling are equal. A `netem` qdisc under that class does the rest.

Segmentation offloads (GSO, TSO and GRO) are disabled with ethtool ioctls. Otherwise
the qdisc would see large merged packets and apply limits to those.

### Open vSwitch

Each change is an OVSDB transaction that adds or removes bridge, port, interface and
controller rows. Settings map to columns:

| Setting | Where in OVSDB |
|---|---|
| VLANs | `tag` and `trunks` of the port |
| Datapath ID | `other_config:datapath-id` of the bridge |
| No controller | `fail_mode=standalone`: the bridge works as a learning switch |
| Remote or spawned controller | `fail_mode=secure`: only the controller's flows apply |

### NAT

`nat0` is a host connected to the first switch and, through an extra veth pair, to the
root namespace. That pair uses the first free /30 in `169.254.0.0/17`. nanonet adds a
route to the topology's network and enables IP forwarding, and restores its previous
value when the last lab with NAT is removed. Routing needs no other tools; only
masquerading, which gives Internet access, uses `iptables` or `nft`.

### CPU limits

Each limited host gets a cgroup v2 group, which commands join between `fork` and
`exec`. An index file in the lab's namespace directory lets `nanonet exec` find the
group from another process.

### State files

State files in `/run/nanonet` list everything a lab created, and which process owns it.
The process is identified by PID and start time, because Linux reuses PIDs.
`nanonet clean` uses them to remove labs whose process is gone. See also
[Running labs side by side](benchmarks.md#running-labs-side-by-side).
