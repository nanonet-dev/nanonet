# Experiments

An experiment deploys a topology, changes it on a schedule and checks the result. The
schedule and the checks go in a **scenario** file, so you can repeat the experiment on
your machine or in CI.

## Run one

```bash
sudo nanonet run topology.yaml --scenario scenario.yaml
```

This scenario slows a link down and checks that the network still works:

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

nanonet runs the steps, then the checks. It prints `PASS` or `FAIL` for each check,
removes the network and exits with an error if any check failed.

The [examples](../examples/README.md#scenarios) include scenarios for link failures,
throughput and OpenFlow.

To develop a scenario, deploy the topology with `nanonet up` and run
`scenario <file>` in the shell as often as you like. Changes made by its steps stay in
place between runs.

## Scenario format

| Field | Description |
|---|---|
| `name` | Scenario name |
| `steps` | Changes to make; see [Steps](#steps) |
| `duration` | When to start the checks, counted from the start (default: right after the last step) |
| `checks` | What to verify at the end; see [Checks](#checks) |

All are optional. Unknown fields, and fields that a step's action does not use, are
errors.

### Steps

Each step has a time `at`, counted from the start (`500ms`, `2s`), and an `action`:

| `action` | Fields | What it does |
|---|---|---|
| `link_down`, `link_up` | `a`, `b` | Disconnect or reconnect a link |
| `link_params` | `a`, `b`, `params` | Replace the link's conditions with a [parameter spec](cli.md#link-parameter-specs) |
| `link_clear` | `a`, `b` | Remove the link's conditions |
| `exec` | `host`, `command` | Run a shell command in a host |
| `capture` | `host`, `interface`, `output` | Capture packets to a file until the checks start; needs `tcpdump` |
| `add_flow` | `switch`, `flow` | Add an OpenFlow flow |
| `del_flows` | `switch`, optional `match` | Delete matching flows, or all of them |

- Steps run one at a time. An `exec` command delays later steps until it finishes; end
  it with `&` to keep it running in the background.
- An `exec` command that fails does not fail the scenario. Verify its effect with a
  check.

### Checks

| `type` | Fields | Passes if |
|---|---|---|
| `ping` | `source`, `target`, optional `timeout` in seconds (default 2) | One ping gets a reply |
| `latency_max_ms` | `source`, `target`, `max`, optional `samples` (default 4) | The average round trip is at most `max`, with no loss |
| `loss_max_percent` | `source`, `target`, `max`, optional `samples` (default 4) | At most `max` percent of pings are lost |
| `throughput_min_mbps` | `source`, `target`, `min`, optional `seconds` (default 2) | TCP throughput is at least `min`; needs `iperf` or `iperf3` |

- Checks run one after another, after all steps. They see the network as the last step
  left it.
- Leave a margin in `max` and `min`, because results [vary](measurement.md#accuracy).
- With the default 4 samples, each lost ping counts as 25% loss. To measure small
  losses, raise `samples`.

### OpenFlow steps

These steps need an [Open vSwitch](yaml-reference.md#node-fields) switch and the
`ovs-ofctl` tool. This blocks traffic from port 1 for half a second:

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

- `match` ignores priorities, so `in_port=1` would delete every flow for that port. Tag
  flows with a `cookie`, as here, to delete only those.
- Open vSwitch can take a moment to apply a change to recent traffic. Set `duration` a
  little later than the last step.

[OpenFlow flows](cli.md#openflow-flows) explains port numbers and the default flow.

## Artifacts

`--artifacts <dir>` saves what you need to look into a result later:

| File | Contents |
|---|---|
| `scenario.json` | Check results, if there was a scenario |
| `topology.json` | Hosts, switches and links as deployed |
| `links.txt` | Interfaces and conditions of each link |
| `stats.json` | Bytes, packets, errors and drops per interface |
| `hosts/<name>-net.txt` | Addresses, routes and neighbours of each host; needs the `ip` command |
| `metadata.json` | nanonet version, kernel, time, and the topology's name, size and hash |

The hash currently differs between runs of the same topology, so do not use it to
compare them.

In the shell, `artifacts <dir>` writes the same files except `scenario.json`.

## Run in CI

See [CI pipelines](operations.md#ci-pipelines).
