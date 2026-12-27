# Experiments

`nanonet run` deploys a YAML topology, runs an optional timed scenario,
evaluates assertions, writes optional artifacts and tears the lab down.

```bash
sudo nanonet run examples/topologies/basic.yaml \
  --scenario examples/scenarios/link-impairment.yaml \
  --artifacts /tmp/nanonet-run
```

It prints `PASS` or `FAIL` for each check and exits non-zero if any fails, so it
can run in CI. The example scenario captures packets and needs `tcpdump`.

A small scenario that slows a link down and checks the result:

```yaml
name: slow-link
duration: 1s
steps:
  - at: 500ms
    action: link_params
    a: h1
    b: s1
    params: delay=20ms
checks:
  - type: latency_max_ms
    source: h1
    target: h2
    max: 60
  - type: loss_max_percent
    source: h1
    target: h2
    max: 0
```

## Scenario format

Top-level fields:

| Field | Required | Description |
|---|---|---|
| `name` | No | Scenario name |
| `duration` | No | Total run time; defaults to the last step timestamp |
| `steps` | No | Changes to make, in time order |
| `checks` | No | Assertions evaluated after the last step (or duration) |

Step fields:

| Field | Description |
|---|---|
| `at` | Offset from scenario start (`500ms`, `2s`, `1.5s`) |
| `action` | `link_down`, `link_up`, `link_params`, `link_clear`, `exec`, `capture`, `add_flow`, `del_flows` |
| `a`, `b` | Link endpoints for link actions |
| `params` | Link parameter spec for `link_params`, including `rev_*` overrides |
| `host`, `command` | Host and shell command for `exec` |
| `host`, `interface`, `output` | Packet capture settings for `capture` (uses `tcpdump`) |
| `switch`, `flow` | Open vSwitch switch and flow for `add_flow`, in `ovs-ofctl` syntax |
| `switch`, `match` | Switch and flows to delete for `del_flows`; without `match`, all of them |

Check types:

| `type` | Fields | Pass condition |
|---|---|---|
| `ping` | `source`, `target`, optional `timeout` in seconds (default 2) | One ping succeeds |
| `latency_max_ms` | `source`, `target`, `max`, optional `samples` (default 4) | No ping is lost and the average RTT <= `max` |
| `loss_max_percent` | `source`, `target`, `max`, optional `samples` (default 4) | Measured loss <= `max`. An unreachable target counts as 100% |
| `throughput_min_mbps` | `source`, `target`, `min`, optional `seconds` (default 2) | iperf TCP throughput >= `min` |

Captures stop before the checks run, so they do not include the checks' traffic. An
`exec` command runs in the foreground: later steps wait until it finishes. Checks
run one after another.

Unknown fields, and step fields that the action does not use, are errors.

### OpenFlow steps

```yaml
duration: 2s
steps:
  - at: 500ms
    action: add_flow
    switch: s1
    flow: cookie=1,priority=100,in_port=1,actions=drop
  - at: 1s
    action: del_flows
    switch: s1
    match: cookie=1/-1
```

- Flow steps need the `ovs-ofctl` tool. See [OpenFlow flows](cli.md#openflow-flows)
  for port numbers and the default flow.
- `match` ignores priorities: `in_port=1` deletes every flow for that port. Tag
  flows with a `cookie` to delete them selectively.
- Checks start right after the last step. OVS can take a moment to apply flow
  changes to recent traffic, so set `duration` a little later than the last step.

See [`openflow.yaml`](../examples/scenarios/openflow.yaml) for a
complete example.

To develop a scenario, deploy with `nanonet up` and run `scenario <file>` in the
shell. `stats`, `metadata` and `artifacts <dir>` are available there too.

## Artifact directory

`--artifacts <dir>` (or `Runtime::collect_artifacts`) writes:

- `metadata.json`: nanonet version, kernel release, timestamp, PID, and the
  topology's name, size and hash. The hash currently differs between runs of the
  same topology, so do not use it to compare them;
- `topology.json`: normalized host, switch and link description;
- `stats.json`: per-link-endpoint rx/tx byte, packet, error and drop counters;
- `links.txt`: deployed link endpoints and per-direction shaping parameters;
- `hosts/<name>-net.txt`: `ip addr`, `ip route`, `ip neigh` and `ip -s link`
  from each host (needs the `ip` command);
- `scenario.json` (only from `nanonet run --scenario`): check results.
