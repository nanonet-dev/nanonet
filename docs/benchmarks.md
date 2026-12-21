# Performance and isolation

## Deployment performance

nanonet reuses one rtnetlink socket per namespace for the lifetime of a
deployment, configures host namespaces in parallel, and drives all sockets from
a shared Tokio runtime. Link creation moves each host endpoint into its
namespace and renames it to the topology-facing name (`h1-eth0`), while all
root-namespace resources receive a short deployment prefix.

Measure deployment and teardown time for a single-switch star topology:

```bash
mkdir -p /tmp/nanonet-bench/netns /tmp/nanonet-bench/run
unshare -Urmn env \
  NANONET_NETNS_DIR=/tmp/nanonet-bench/netns \
  NANONET_RUN_DIR=/tmp/nanonet-bench/run \
  cargo run -p nanonet --example bench -- 50
```

The example prints `deploy_ms` and `teardown_ms`. Run with an optimized build
(`--release`) when comparing machines (add `--release` after `cargo` before
`run`).

## Concurrent labs and isolation

Each deployment allocates:

- a lab-scoped namespace directory beneath `NANONET_NETNS_DIR`
  (`<base>/<topology>-<pid>-<token>-<counter>/<host>`);
- a short five-hex-digit prefix (`nXXXXX-`) for bridges, switch-side veths, OVS
  bridges, temporary veths and NAT upstream interfaces created in the root
  namespace;
- a state file recording the lab namespace directory and kernel resource names.

This lets multiple deployments use the same topology node names (`h1`, `s1`, …)
at the same time. Names that would exceed the 15-character Linux interface
limit are replaced with a stable hash of the friendly name, while host-side
interfaces inside each namespace keep their friendly `<node>-eth<port>` names.

The ignored integration test `concurrent_labs_with_same_node_names_are_isolated`
verifies two simultaneous deployments with identical node names and separate
address ranges.
