# Performance and isolation

## Measure deployment time

The `bench` example deploys one switch with the given number of hosts and prints
how long deployment and teardown take. From a checkout, without root:

```bash
mkdir -p /tmp/nanonet-bench/netns /tmp/nanonet-bench/run
unshare -Urmn env \
  NANONET_NETNS_DIR=/tmp/nanonet-bench/netns \
  NANONET_RUN_DIR=/tmp/nanonet-bench/run \
  cargo run --release -p nanonet --example bench -- 50
```

```text
hosts=50 links=50 deploy_ms=... teardown_ms=...
```

Results depend on the kernel and the machine, so only compare runs from the same
one.

To keep deployment fast, nanonet talks to the kernel directly instead of starting
`ip` and `tc` processes, reuses one netlink socket per namespace and configures
hosts in parallel.

## Running labs side by side

Several labs can run at the same time, even with the same node names. Each
deployment gets:

- its own directory for host namespaces;
- a prefix such as `n19ef7-` for everything it creates in the root namespace:
  bridges, switch ports and NAT interfaces;
- its own state file, so `nanonet clean` can remove one lab without touching the
  others.

Interfaces inside hosts keep their plain names (`h1-eth0`). Prefixed names that
would exceed Linux's 15-character limit are replaced with a hash.

Some things are not isolated:

- `nanonet exec h1` finds hosts by name only. If several running labs have an
  `h1`, it uses one of them.
- Labs that share an OpenFlow controller need different
  [datapath IDs](cli.md#datapath-ids).
- Labs with NAT need different networks: set `ipbase` in the topology or pass
  `--ipbase`.
