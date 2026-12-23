# Experiment scenarios and artifacts

`nanonet run` deploys a YAML topology, runs an optional timed scenario,
evaluates assertions, writes optional artifacts and tears the lab down.

```bash
nanonet run examples/topology.yaml \
  --scenario examples/scenario.yaml \
  --artifacts /tmp/nanonet-run
```

## Scenario format

Top-level fields:

| Field | Required | Description |
|---|---|---|
| `name` | No | Scenario name |
| `duration` | No | Total run time; defaults to the last step timestamp |
| `steps` | No | Timed topology mutations |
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
| `ping` | `source`, `target`, optional `timeout` | One ICMP echo succeeds |
| `latency_max_ms` | `source`, `target`, `max`, optional `samples` | Zero loss and average RTT <= `max` |
| `loss_max_percent` | `source`, `target`, `max`, optional `samples` | Measured loss <= `max` |
| `throughput_min_mbps` | `source`, `target`, `min`, optional `seconds` | iperf throughput >= `min` |

Steps are applied at their timestamps while the scenario runner waits. Capture
processes started by `capture` are killed at the end of the run. Checks run in
order and a failing check makes `nanonet run` exit non-zero.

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

See [`openflow_scenario.yaml`](../examples/openflow_scenario.yaml) for a
complete example.

`nanonet run` is non-interactive; use `nanonet up` when you want the
interactive shell. Inside the shell, `scenario <file>`, `stats`, `metadata`
and `artifacts <dir>` expose the same features.

## Artifact directory

`--artifacts <dir>` (or `Runtime::collect_artifacts`) writes:

- `metadata.json`: nanonet version, kernel release, timestamp, PID, topology
  name, deterministic topology hash and topology counts;
- `topology.json`: normalized host, switch and link description;
- `stats.json`: per-link-endpoint rx/tx byte, packet, error and drop counters;
- `links.txt`: deployed link endpoints and per-direction shaping parameters;
- `hosts/<name>-net.txt`: `ip addr`, `ip route`, `ip neigh` and `ip -s link`
  captured inside each host namespace;
- `scenario.json` (from `nanonet run`): check results.
