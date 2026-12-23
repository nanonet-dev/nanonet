# Troubleshooting

## `sudo: nanonet: command not found`

`sudo` normally replaces `PATH` with its own `secure_path`, which excludes user
directories. This affects `cargo install` (`~/.cargo/bin`) and copies in
`~/.local/bin`, used by older installer versions and when `sudo` is unavailable.
Some distributions also leave `/usr/local/bin` out of `secure_path`. Invoke the
path resolved by your user's shell:

```bash
sudo "$(command -v nanonet)" up topology.yaml
```

Alternatively, move the binary to `/usr/local/bin`. For a copy in
`~/.local/bin`:

```bash
sudo install -m 0755 ~/.local/bin/nanonet /usr/local/bin/nanonet
rm ~/.local/bin/nanonet
hash -r
```

Removing the old copy matters: it could otherwise run instead of the new one
when you are not using `sudo`.

Then `sudo nanonet up topology.yaml` works directly, as does
`sudo nanonet upgrade`.

## `not running as root`

Deployment needs `CAP_NET_ADMIN` and `CAP_SYS_ADMIN`, or an unprivileged user
namespace. Either run with `sudo`, use `nanonet --rootless ...`, or run inside:

```bash
unshare -Urmn ...
```

`nanonet validate` works without root. Run `nanonet doctor` to see which
capabilities and directories are available.

## Namespace directory not writable

With `--rootless`, `NANONET_NETNS_DIR` and `NANONET_RUN_DIR` default to
per-UID temporary directories. With `sudo`, defaults are `/run/netns` and
`/run/nanonet`. You can override both:

```bash
sudo env NANONET_NETNS_DIR=/run/netns NANONET_RUN_DIR=/run/nanonet nanonet up topology.yaml
```

## `namespace 'h1' already exists` or stale resources

```bash
sudo nanonet list
sudo nanonet clean
```

`clean` skips topologies whose owning process is still alive unless `--force`
is passed. Process start times are recorded to avoid PID-reuse false positives.

## OVS errors

Start `ovsdb-server` and `ovs-vswitchd` on the host, or point
`NANONET_OVS_DB_SOCK` at a private OVSDB socket. `nanonet doctor` reports the
configured socket path and whether it exists. VLAN settings (`vlan`,
`vlan_trunks`) require an Open vSwitch switch; Linux bridges reject them.

## `ping` / `iperf` / `iperf3` missing

Install `iputils-ping` and `iperf`/`iperf3`. `pingall`/`pingpair` use system
`ping`; throughput tests prefer `iperf` and fall back to `iperf3`. Throughput
checks in scenarios fail clearly if neither is installed.

## NAT external connectivity

The NAT node, routes and forwarding are native. For masquerade install
`iptables` or `nft`; without either, the NAT gateway can still route to networks
reachable from the root namespace that have return routes.

## Links look slower / faster than configured

- `delay` is one-way per direction, so symmetric `delay: 5ms` gives about 10 ms
  RTT per link.
- GSO/TSO/GRO offloads are disabled automatically on link interfaces by nanonet;
  virtualized or loaded hosts can add scheduling noise.
- See [Shaping & measurement](measurement.md) for expected tolerances and
  accuracy tests.

## Scenario check failures

`nanonet run` prints PASS/FAIL detail per check and writes `scenario.json`
when `--artifacts` is used. Run the same topology interactively with
`nanonet up` and inspect `stats`, `<host> ip addr`, or `scenario <file>` to
debug. Check that scenario step timestamps are non-decreasing and `duration`
is not shorter than the last step.

## Debug logging

Set `RUST_LOG=nanonet=debug` (or `trace`) when running CLI commands to see link
setup and OVSDB details.
