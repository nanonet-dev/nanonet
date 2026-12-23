# Architecture and concepts

## Concepts

### Hosts

A **Host** is a persistent Linux **network namespace** (`netns`) backed by a
bind mount in the namespace directory (`/run/netns` by default). Each host gets
its own loopback, routing table, firewall rules and network interfaces. Commands
execute inside the namespace with `setns`. Hosts can optionally enable IPv4/IPv6
forwarding (`forwarding: true`) for router roles and can receive additional
interface addresses through `Host::add_address_to_interface`.

### Switches

- **Linux bridge** (`LinuxBridge`): a Linux bridge created in the root network
  namespace with `<switch>-ethN` ports.
- **Open vSwitch** (`OpenvSwitch`): nanonet speaks the **OVSDB JSON-RPC
  protocol** directly over `/var/run/openvswitch/db.sock` (or
  `NANONET_OVS_DB_SOCK`) to create bridges, ports, interfaces, controllers,
  fail modes and port VLAN tag/trunk settings, then manages veth ports and
  traffic shaping natively. `ovs-vsctl` and `ovs-ofctl` are not invoked.

### Controllers and SDN

Controller specs support:

- `default` / `standalone`: OVS standalone learning (no external controller);
- `none`: no controller configuration;
- `remote,ip=127.0.0.1,port=6653` or `remote,target=tcp:...`: attach OVS to a
  remote OpenFlow controller (`fail_mode=secure`);
- `cmd=<command>,ip=...,port=...`: spawn a controller process, wait for its TCP
  target to listen, connect switches to it, and kill it during teardown.

Per-switch `controller` fields in YAML override the topology-level controller.
Datapath IDs are fixed through `other_config:datapath-id`; `Topology::build`
derives them from the `dpid` field or the switch name.

### Links and traffic control

Each link is a **veth pair**. A qdisc on an endpoint shapes traffic leaving that
interface: the `node_a` endpoint shapes `node_a -> node_b` and the `node_b`
endpoint shapes `node_b -> node_a`. Link characteristics are applied natively
via rtnetlink: bandwidth uses an **HTB** root qdisc and leaf class, while
latency, jitter, packet loss, corruption, reordering, duplication and
`max_queue_size` use a **netem** leaf (`TCA_OPTIONS` encoded directly, with no
`tc` subprocess). GSO/TSO/GRO offloads are disabled with ethtool ioctls so
shaping is not bypassed by segmentation offload. Link shaping can be replaced or
cleared at runtime (`set_link_params`, `set_link_params_directional` / REPL
`link ... clear`); see [Shaping & measurement](measurement.md).

### Addressing, VLANs, NAT and state

- IPv6 auto-allocation from `ipbase6`; explicit IPv4/IPv6 addresses and
  gateways supported; CIDR suffix syntax accepted.
- Deterministic hashed or sequential MAC policy (`--mac`); static ARP/NDP
  entries (`--arp`).
- OVS access VLAN tags and trunk lists on switch-side link ports (`vlan`,
  `vlan_trunks`, `ovs::set_port_vlan`, REPL `ovs-vsctl set port ...`).
- NAT gateway node (`nat0`) with an upstream veth to the root namespace,
  topology route, forwarding, and saved/restored `ip_forward`. Masquerade is
  configured with `iptables` or `nft` when available; routing/forwarding itself
  is native.
- Crash-recovery state in `/run/nanonet` records hosts, bridges, OVS bridges,
  links, NAT cleanup data, namespace directory and owning process start time.
  Teardown kills processes left in host namespaces and removes root-side veth
  ends explicitly.
- Each deployment gets a lab-scoped namespace directory and prefixed kernel
  names for root-namespace resources, allowing concurrent labs with identical
  topology node names. See [Benchmarks & isolation](benchmarks.md).

### Native invariants

Production setup and teardown does not invoke `ip`, `tc`, `brctl`, `ip netns`,
`ovs-vsctl`, or `ovs-ofctl`. OVSDB is spoken natively. The only subprocesses
are user workloads (`ping`, `iperf`, `/bin/sh -c ...`, `xterm`, `tcpdump`,
spawned controllers) and optional `iptables`/`nft` for NAT masquerade when
installed.

## Layers

- `topology.rs` — declarative blueprint, YAML parsing, validation, IPv4/IPv6
  address allocation, MAC/ARP/NAT/controller/VLAN/forwarding options. The
  builder accumulates errors and returns them from `build()`, which is
  idempotent.
- `topology/templates.rs` — compact topology templates (`single`, `reversed`,
  `linear`, `tree`, `torus`).
- `config.rs` — host/switch/link/controller configuration types, directional
  link params, VLAN settings and controller spec parsing.
- `runtime/namespace.rs` — persistent network namespaces in per-lab
  subdirectories of the namespace directory; teardown kills processes still
  attached to the namespace before unmounting.
- `runtime/netlink.rs` — synchronous facade and `NetlinkPool` over rtnetlink.
  Sockets are created *inside* the target namespace (the namespace guard is
  released immediately because the socket remains bound to its namespace) and
  driven by a shared multi-thread Tokio runtime. Supports links, renaming,
  addresses, routes, neighbours, netem/HTB qdiscs and ethtool offload ioctls.
  A pool caches one handle per namespace for the lifetime of a deployment.
- `runtime/lab.rs` — lab-scoped namespace directory and short kernel-name
  prefixes/hash names, including temporary veth naming for concurrent labs.
- `runtime/host.rs` — host namespace, loopback/address/IPv6/gateway/forwarding
  configuration, additional interface addresses, command execution and
  background processes via `setns`, terminal/program spawning, TCP port
  readiness polling, ping statistics and interface counters.
- `runtime/cgroup.rs` — one cgroup v2 group per CPU-limited host. Commands join
  it between `fork` and `exec`; an index file in the lab namespace directory lets
  `nanonet exec` find it from another process.
- `runtime/switch.rs` — unified `Switch` abstraction with
  `SwitchKind::LinuxBridge` and `SwitchKind::OpenVSwitch`, including OVS port
  VLAN tag/trunk config and user-facing vs kernel names.
- `runtime/ovs.rs` — native OVSDB JSON-RPC client over the Unix socket with
  stream JSON framing, transactions for bridges/ports/interfaces/controllers,
  VLAN tag/trunk columns, fail mode, STP and datapath type. No `ovs-vsctl`
  subprocesses; OpenFlow flow commands run the optional `ovs-ofctl`.
- `runtime/controller.rs` — spawned external controller process lifecycle with
  TCP readiness probing and process cleanup.
- `runtime/link.rs` — deployed veth metadata, deterministic/sequential MAC
  helpers and interface-name validation.
- `runtime/tc.rs` — native `netem` and `htb` option encoding: netem delay,
  jitter, loss, corrupt, reorder, duplication, queue limit, optional rate; HTB
  root glob and class parameters, rate tables and 64-bit rate attributes.
- `runtime/nat.rs` — NAT gateway namespace with upstream veth, routes,
  forwarding, saved/restored `ip_forward` and optional `iptables`/`nft`
  masquerade.
- `runtime/state.rs` — crash-recovery state in `/run/nanonet` including hosts,
  bridges, OVS bridges, NAT cleanup data, lab namespace directory and process
  start time.
- `runtime/exec.rs` — `pre_exec` `setns` argv execution for `nanonet exec`.
- `runtime/hosts.rs` — per-lab hosts file, bind-mounted over `/etc/hosts` in a
  private mount namespace for each command so node names resolve.
- `experiment.rs` — timed scenario parsing/execution, structured checks,
  metadata and artifact collection.
- `nanonet-cli` — `clap` commands, signal handling, daemon HTTP API,
  `ovs-vsctl`/`dpctl` subset, `run`/`serve`/`doctor`, monitoring commands and
  the interactive shell.

## Deploy lifecycle

1. Validate topology and allocate missing IPv4/IPv6 addresses. When NAT is
   enabled, allocate `nat0` from `ipbase`, attach it to the first switch and set
   missing host gateways to it. Allocate a lab scope and write provisional state
   before touching the kernel.
2. Spawn external controller processes if configured.
3. Create one network namespace per host in the lab-scoped directory.
4. Create one switch per switch config (Linux bridge or OVS bridge via OVSDB)
   with prefixed kernel names.
5. For each link:
   - create a uniquely named temporary veth pair in the root namespace;
   - move host ends into their namespace with `IFLA_NET_NS_FD` and rename them
     to `<node>-eth<port>`;
   - rename switch ends to the lab-prefixed root names and attach them to a
     Linux bridge with `IFLA_MASTER` or add an OVS port through OVSDB;
   - set deterministic/sequential/custom MACs, bring interfaces up, disable
     offloads and install HTB+netem shaping for the appropriate direction;
   - apply OVS VLAN tag/trunk settings when configured.
6. Configure host namespaces in parallel (loopback, addresses, IPv6, gateways,
   forwarding); install static ARP/NDP entries when requested using pooled
   netlink handles.
7. If NAT is enabled, create the upstream veth pair, route, forwarding and
   optional masquerade rules.
8. Write the final state file and enter the shell (or run scenarios/tests and
   tear down).

Teardown removes link shaping/routes/NAT, kills processes in host namespaces,
deletes namespaces, removes the lab namespace directory, deletes bridges and OVS
bridges, kills spawned controllers, restores forwarding settings and removes the
state file. `Runtime` implements `Drop`, and teardown is idempotent, so partial
deployments and Ctrl-C paths are cleaned up.

## Namespace and threading safety

`setns` is per-thread. A netlink or ioctl socket is created while the calling
thread is inside the target namespace and remains bound to it after the thread
returns to the root namespace. Requests are driven by a shared Tokio runtime;
host namespaces can be configured concurrently from independent threads because
each thread enters its own namespace only while creating its socket. Workload
commands use `CommandExt::pre_exec` to call `setns` immediately before `exec`,
so the parent CLI never changes namespace.

Namespace creation mirrors `ip netns add`: a short-lived child unshares
`CLONE_NEWNET`, bind-mounts `/proc/self/ns/net` onto the target file, and exits.
The parent checks the child's exit status. The base namespace directory is made
a shared mount before bind-mounting to avoid propagation into the host mount
namespace; lab subdirectories inherit propagation from it so they remain
removable.

## Traffic control encoding

Link parameters are encoded directly via rtnetlink. Links without bandwidth use
a root `netem` qdisc: the `TCA_OPTIONS` payload is a raw `struct tc_netem_qopt`
followed by `TCA_NETEM_LATENCY64`, `TCA_NETEM_JITTER64`, `TCA_NETEM_REORDER`
and `TCA_NETEM_CORRUPT` attributes. The qopt `limit` field carries
`max_queue_size` and the `duplicate` field carries duplication probability.
Links with bandwidth use a root `htb` qdisc (`TCA_HTB_INIT`, default class 1:1),
a leaf `htb` class (`TCA_HTB_PARMS`, rate/ceil tables, 64-bit rate attributes)
with rate == ceil, and a `netem` leaf qdisc underneath for delay/loss/etc.
GSO/TSO/GRO offloads are disabled with ethtool ioctls on link interfaces.
Clearing link parameters deletes the root qdisc idempotently. No `tc` process is
started.

## SDN and controllers

Open vSwitch bridges are managed through OVSDB JSON-RPC transactions: the root
`Open_vSwitch` row is ensured, bridge/port/interface rows are inserted or
deleted, `next_cfg` is bumped, and controller rows are linked. Bridges default
to `fail_mode=standalone` (learning switch); remote or spawned controllers switch
them to `fail_mode=secure`. Port VLAN settings update the `Port` row's `tag`
and `trunks` columns. External controller processes are started with
`/bin/sh -c`, probed with TCP `connect` on `tcp:`/`ptcp:` targets, and killed
on teardown.

## Tests

Unit tests cover parsing, validation, address allocation, templates, controllers,
state serialization, directional shaping, netem/HTB encoding, OVSDB value/VLAN
helpers and scenarios. CLI smoke tests deploy without root inside a user
namespace, including NAT, static ARP/MAC, scenarios/artifacts, daemon health,
rootless re-exec, OVS with a private `ovsdb-server`/`ovs-vswitchd` and VLAN
ports, and iperf. Root integration tests (ignored by default) cover namespace
process cleanup, gateway/ARP configuration, forwarding, link shaping
accuracy/reset, concurrent lab isolation and NAT forwarding restoration:

```bash
unshare -Urmn cargo test -p nanonet --test runtime -- --ignored --test-threads=1
```

The environment overrides `NANONET_NETNS_DIR`, `NANONET_RUN_DIR` and
`NANONET_OVS_DB_SOCK` exist for this test workflow; production defaults are
`/run/netns`, `/run/nanonet` and `/var/run/openvswitch/db.sock`.
