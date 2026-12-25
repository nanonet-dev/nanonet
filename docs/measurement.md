# Link shaping

## Direction

Each link has two directions, shaped separately. For a link between `node_a` and
`node_b`:

- the link's parameters apply to traffic from `node_a` to `node_b`;
- `reverse` parameters apply from `node_b` to `node_a`. Anything not set there is
  the same in both directions.

`delay` and `jitter` are therefore one-way. A link with `delay: 5ms` adds about
10 ms to the round-trip time, and a path over two such links about 20 ms.

To make the directions differ:

| Where | How |
|---|---|
| YAML | A `reverse` map on the link |
| Shell, `--link`, scenarios and daemon | `rev_*` keys |
| Rust | `Topology::connect_directional`, `Runtime::set_link_params_directional` |

```yaml
links:
  - node_a: h1
    node_b: s1
    bw: 10
    delay: 5ms
    reverse:
      bw: 2
      delay: 25ms
```

The same link, changed from the shell:

```text
nanonet> link h1 s1 bw=10,delay=5ms,rev_bw=2,rev_delay=25ms
```

Changing a link replaces all its parameters; those you leave out are removed.

## How it is applied

A link is a veth pair, and a queueing discipline (qdisc) on each end shapes the
traffic leaving it. Bandwidth uses HTB; delay, jitter, loss, corruption,
reordering, duplication and the queue limit use netem. nanonet turns off
segmentation offloads (GSO, TSO and GRO) on these interfaces, so that limits apply
to real packets instead of large merged ones. See
[Traffic control encoding](architecture.md#traffic-control-encoding) for details.

## Accuracy

Expect up to a few milliseconds of noise in delays, and more on busy or virtual
machines. Leave a margin in checks: for a 20 Mbps link, test for at least 15 Mbps
rather than exactly 20.

Everything shares your machine's CPUs. When they are saturated, results reflect
the machine and not the emulated network. [CPU limits](operations.md#cpu-limits)
keep one host from starving the others.

The [runtime tests](development.md#test-commands) deploy real topologies and check:

- the round-trip time of a link with 15 ms each way, and of one with 5 ms and
  35 ms;
- iperf throughput on a 20 Mbps link;
- bandwidth and delay combined on one link.
