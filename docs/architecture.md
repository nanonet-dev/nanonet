# Nanonet architecture

## Layers

- `topology.rs` — declarative blueprint, YAML parsing, validation, IPv4/IPv6 address
  allocation, MAC/ARP/NAT/controller options. The builder accumulates errors and
  returns them from `build()`, which is idempotent.
- `topology/templates.rs` — compact topology templates (`single`, `reversed`, `linear`,
  `tree`, `torus`).
- `config.rs` — host/switch/link/controller configuration types and controller spec
  parsing (`standalone`, `none`, remote target, spawned process).
- `runtime/namespace.rs` — persistent network namespaces in `/run/netns`; teardown
  kills processes still attached to the namespace before unmounting.
- `runtime/netlink.rs` — synchronous facade over rtnetlink. Each operation creates
  a current-thread Tokio runtime and a netlink socket *inside* the namespace that
  should own it; the namespace guard is released immediately after socket creation
  because the socket remains bound to its namespace. Supports links, addresses,
  routes, neighbours and netem qdiscs.
- `runtime/host.rs` — host namespace, loopback/address/IPv6/gateway/forwarding
  configuration, additional interface addresses, command execution and background
  processes via `setns`, terminal/program spawning, TCP port readiness polling and
  interface counters.
- `runtime/switch.rs` — unified `Switch` abstraction with `SwitchKind::LinuxBridge`
  and `SwitchKind::OpenVSwitch`, including OVS port VLAN tag/trunk config.
- `runtime/ovs.rs` — native OVSDB JSON-RPC client over the Unix socket with stream
  JSON framing, transactions for bridges/ports/interfaces/controllers, fail mode,
  STP and datapath type. No `ovs-vsctl`/`ovs-ofctl` subprocesses.
- `runtime/controller.rs` — spawned external controller process lifecycle with TCP
  readiness probing and process cleanup.
- `runtime/link.rs` — deployed veth metadata, deterministic/sequential MAC helpers
  and interface-name validation.
- `runtime/tc.rs` — native `netem` option encoding including bandwidth rate, delay,
  jitter, loss, corrupt, reorder and queue limit.
- `runtime/nat.rs` — NAT gateway namespace with upstream veth, routes, forwarding,
  saved/restored `ip_forward` and optional `iptables`/`nft` masquerade.
- `runtime/state.rs` — crash-recovery state in `/run/nanonet` including hosts,
  bridges, OVS bridges, NAT cleanup data and process start time.
- `runtime/exec.rs` — `pre_exec` `setns` argv execution for `nanonet exec`.
- `experiment.rs` — timed scenario parsing/execution, structured checks,
  metadata and artifact collection.
- `nanonet-cli` — `clap` commands, signal handling, `ovs-vsctl`/`dpctl` subset,
  `run`/`serve`/`doctor`, monitoring commands and the interactive shell.

## Deploy lifecycle

1. Validate topology and allocate missing IPv4/IPv6 addresses. When NAT is enabled,
   allocate `nat0` from `ipbase`, attach it to the first switch and set missing host
   gateways to it.
2. Spawn external controller processes if configured.
3. Create one network namespace per host.
4. Create one switch per switch config (Linux bridge or OVS bridge via OVSDB).
5. For each link:
   - create a veth pair named `<node>-eth<port>` (hosts start at port 0,
     switches at port 1),
   - move host ends into their namespace with `IFLA_NET_NS_FD`,
   - attach switch ends to a Linux bridge with `IFLA_MASTER` or add an OVS port
     through OVSDB,
   - set deterministic/sequential/custom MACs and bring interfaces up,
   - install a `netem` qdisc on each endpoint when link parameters are set.
6. Bring up loopback, assign IPv4/IPv6 addresses, add default gateway routes; install
   static ARP/NDP entries when requested.
7. If NAT is enabled, create the upstream veth pair, route, forwarding and optional
   masquerade rules.
8. Write the final state file and enter the REPL (or run tests / teardown).

Teardown removes link shaping/routes/NAT, kills processes in host namespaces,
deletes namespaces, bridges and OVS bridges, kills spawned controllers, restores
forwarding settings and removes the state file. `Runtime` implements `Drop`, and
teardown is idempotent, so partial deployments and Ctrl-C paths are cleaned up.

## Namespace safety

`setns` is per-thread. Nanonet never runs a multi-threaded Tokio runtime for netlink:
each session enters the target namespace, creates and binds its socket, then restores
the original namespace. Workload commands use `CommandExt::pre_exec` to call `setns`
immediately before `exec`, so the parent CLI never changes namespace.

Namespace creation mirrors `ip netns add`: a short-lived child unshares
`CLONE_NEWNET`, bind-mounts `/proc/self/ns/net` onto the target file, and exits. The
parent checks the child's exit status. `/run/netns` is made a shared mount before
bind-mounting to prevent propagation into the host mount namespace.

## Traffic control

Link parameters are encoded directly via rtnetlink. Links without bandwidth use
a root `netem` qdisc: the `TCA_OPTIONS` payload is a raw `struct tc_netem_qopt`
followed by `TCA_NETEM_LATENCY64`, `TCA_NETEM_JITTER64`, `TCA_NETEM_REORDER` and
`TCA_NETEM_CORRUPT` attributes. The qopt `limit` field carries
`max_queue_size` and the `duplicate` field carries duplication probability.
Links with bandwidth use a root `htb` qdisc (`TCA_HTB_INIT`, default class 1:1),
a leaf `htb` class (`TCA_HTB_PARMS`, rate/ceil tables, 64-bit rate attributes)
with rate == ceil, and a `netem` leaf qdisc underneath for delay/loss/etc.
GSO/TSO/GRO offloads are disabled with ethtool ioctls on link interfaces.
Clearing link parameters deletes the root qdisc idempotently. No `tc` process is
started.

## SDN and controllers

Open vSwitch bridges are managed through OVSDB JSON-RPC transactions: the root
`Open_vSwitch` row is ensured, bridge/port/interface rows are inserted or deleted,
`next_cfg` is bumped, and controller rows are linked. Bridges default to
`fail_mode=standalone` (learning switch); remote or spawned controllers switch them
to `fail_mode=secure`. External controller processes are started with `/bin/sh -c`,
probed with TCP `connect` on `tcp:`/`ptcp:` targets, and killed on teardown.

## Native invariants

Production setup and teardown must not invoke `ip`, `tc`, `brctl`, `ip netns`,
`ovs-vsctl`, `ovs-ofctl` or `ovs-vsctl`. OVSDB is spoken natively. Subprocesses are
limited to user workloads (`ping`, `iperf`, `/bin/sh -c ...`, `xterm`, `tcpdump`,
spawned controllers) and optional `iptables`/`nft` for NAT masquerade when installed.

## Tests

Unit tests cover parsing, validation, address allocation, templates, controllers,
state serialization, netem encoding and OVSDB value helpers. CLI smoke tests deploy
without root inside a user namespace, including NAT, static ARP/MAC, OVS with a
private `ovsdb-server`/`ovs-vswitchd` and iperf. Root
integration tests (ignored by default) cover namespace process cleanup, gateway/ARP
configuration, link shaping reset and NAT forwarding restoration:

```bash
unshare -Urmn cargo test -p nanonet --test runtime -- --ignored --test-threads=1
```

The environment overrides `NANONET_NETNS_DIR`, `NANONET_RUN_DIR` and
`NANONET_OVS_DB_SOCK` exist for this test workflow; production defaults are
`/run/netns`, `/run/nanonet` and `/var/run/openvswitch/db.sock`.
