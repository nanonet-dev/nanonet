# Shaping semantics and measurement

## Direction model

Every link is a veth pair. A traffic-control qdisc on an interface shapes
traffic **leaving** that interface:

- parameters on the `node_a` endpoint shape `node_a -> node_b`;
- parameters on the `node_b` endpoint shape `node_b -> node_a`.

`delay` and `jitter` are therefore one-way values per direction. A symmetric
link configured with `delay: 5ms` installs a 5 ms delay in each direction and
produces roughly 10 ms round-trip time for a single link. A path through two
such links produces roughly 20 ms round-trip time.

Use the `reverse` map in YAML (or `rev_*` keys in a REPL `link` command) to
shape the two directions independently:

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

In the interactive shell:

```text
nanonet> link h1 s1 bw=10,delay=5ms,loss=1,rev_bw=2,rev_delay=25ms
```

In the Rust API use `Topology::connect_directional`,
`Runtime::set_link_params_directional`, or the `reverse_params` field on
`LinkConfig`.

## Accuracy tests

The ignored root integration tests in `crates/nanonet-core/tests/runtime.rs`
measure deployed topologies instead of only checking parser output:

```bash
unshare -Urmn cargo test -p nanonet --test runtime -- --ignored --test-threads=1
```

The suite includes:

- `symmetric_delay_is_one_way_per_direction`: verifies a 15 ms symmetric delay
  yields roughly 30 ms RTT;
- `asymmetric_delay_sums_both_directions`: verifies 5 ms / 35 ms directional
  delays yield roughly 40 ms RTT;
- `bandwidth_shaping_is_within_tolerance`: verifies an iperf flow on a 20 Mbps
  HTB link stays within a tolerance band;
- `bandwidth_and_delay_shaping_compose`: verifies an HTB class with a netem
  leaf applies both rate and latency.

For small delay values, expect scheduling and loopback noise of a few
milliseconds. For bandwidth tests, keep tolerances loose enough for CPU load
and virtualized environments.
