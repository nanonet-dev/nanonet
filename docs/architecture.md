# Nanonet architecture

## Layers

- `topology.rs` — declarative blueprint, YAML parsing, validation and address
  allocation. The builder accumulates errors and returns them from `build()`.
- `runtime/namespace.rs` — persistent network namespaces in `/run/netns`.
- `runtime/netlink.rs` — synchronous facade over rtnetlink. Every operation
  creates a current-thread Tokio runtime and a netlink socket *inside* the
  namespace that should own it.
- `runtime/host.rs` — host namespace, loopback/address configuration and
  command execution via `setns`.
- `runtime/switch.rs` — Linux bridge lifecycle.
- `runtime/link.rs` — deployed veth metadata, deterministic MAC addresses and
  interface-name validation.
- `runtime/tc.rs` — native `netem` option encoding.
- `runtime/state.rs` — crash-recovery state in `/run/nanonet`.
- `nanonet-cli` — `clap` commands and the Mininet-style REPL.

## Deploy lifecycle

1. Validate topology and allocate missing IPv4 addresses.
2. Create one network namespace per host.
3. Create one Linux bridge per switch.
4. For each link:
   - create a veth pair named `<node>-eth<port>` (hosts start at port 0,
     switches at port 1),
   - move host ends into their namespace with `IFLA_NET_NS_FD`,
   - attach switch ends to the bridge with `IFLA_MASTER`,
   - set deterministic MACs and bring interfaces up,
   - install a `netem` qdisc on each endpoint when link parameters are set.
5. Bring up loopback and assign each host address to its first interface.
6. Write a state file and enter the REPL.

Teardown deletes namespaces first (which destroys their veth ends), then
bridges, then the state file. `Runtime` implements `Drop`, and teardown is
idempotent, so partial deployments and Ctrl-C paths are cleaned up.

## Namespace safety

`setns` is per-thread. Nanonet never runs a multi-threaded Tokio runtime:
each netlink session enters the target namespace, creates its socket, does
its work, and restores the original namespace when the session is dropped.
Workload commands use `CommandExt::pre_exec` to call `setns` immediately
before `exec`, so the parent CLI never changes namespace.

Namespace creation mirrors `ip netns add`: a short-lived child unshares
`CLONE_NEWNET`, bind-mounts `/proc/self/ns/net` onto the target file, and
exits. The parent checks the child's exit status. `/run/netns` is made a
shared mount before bind-mounting to prevent propagation into the host mount
namespace.

## Traffic control

Link parameters are encoded directly as a root `netem` qdisc. The
`TCA_OPTIONS` payload is a raw `struct tc_netem_qopt` followed by
`TCA_NETEM_LATENCY64`, `TCA_NETEM_JITTER64`, `TCA_NETEM_RATE64`,
`TCA_NETEM_REORDER` and `TCA_NETEM_CORRUPT` attributes. No `tc` process is
started.

## Native invariants

Production code must not invoke `ip`, `tc`, `brctl`, `ip netns`, or
`ovs-vsctl`. The only subprocesses are workload commands requested by the
user inside a namespace (`ping`, `iperf`, `/bin/sh -c ...`). A CI grep can
enforce this as the codebase grows.

## Tests

Unit tests cover parsing, validation, address allocation, state
serialization and netem encoding. `Raw` deployments can be smoke-tested
without root in a user namespace:

```bash
mkdir -p /tmp/nanonet/netns /tmp/nanonet/run
unshare -Urmn env \
  NANONET_NETNS_DIR=/tmp/nanonet/netns \
  NANONET_RUN_DIR=/tmp/nanonet/run \
  target/debug/nanonet up examples/topology.yaml --test pingall
```

The environment overrides exist for this test workflow; production defaults
are `/run/netns` and `/run/nanonet`.
