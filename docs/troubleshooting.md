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

Deploying needs root. Use `sudo`, or `nanonet --rootless ...` where the kernel
allows it. `nanonet doctor` shows what is available, and `nanonet validate` always
works without root.

## `--rootless` fails with `Operation not permitted`

The system does not allow unprivileged user namespaces. Ubuntu 23.10 and later
restrict them through AppArmor. To allow them until the next reboot, for every
program:

```bash
sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0
```

This turns off a security protection; using `sudo nanonet` instead avoids that.

## `nanonet exec` cannot find or enter a host

- `host namespace 'h1' is not deployed`: the lab is not running, or it was started
  by another user. Use `sudo` for both commands and check `sudo nanonet list`.
- `Invalid argument` with `--rootless`: `exec` cannot enter rootless labs. See
  [Rootless mode](operations.md#rootless-mode).

## Namespace directory not writable

With `--rootless`, `NANONET_NETNS_DIR` and `NANONET_RUN_DIR` default to
per-UID temporary directories. With `sudo`, defaults are `/run/netns` and
`/run/nanonet`. You can override both:

```bash
sudo env NANONET_NETNS_DIR=/run/netns NANONET_RUN_DIR=/run/nanonet nanonet up topology.yaml
```

## Leftovers from a crash

If nanonet was killed, namespaces and bridges can stay behind. List and remove them:

```bash
sudo nanonet list
sudo nanonet clean
```

`clean` skips labs that are still running, unless you pass `--force`.

## Open vSwitch errors

Make sure that Open vSwitch is installed and running (on Debian and Ubuntu, the
`openvswitch-switch` package and service), or point
`NANONET_OVS_DB_SOCK` at a private OVSDB socket. `nanonet doctor` reports the
configured socket path and whether it exists.

`VLAN settings need ...` means that `vlan` or `vlan_trunks` is on a link where it cannot
work. See [VLANs](yaml-reference.md#vlans).

## `ping` / `iperf` / `iperf3` missing

Install `iputils-ping` and `iperf`/`iperf3`. `pingall`/`pingpair` use system
`ping`; throughput tests prefer `iperf` and fall back to `iperf3`. Throughput
checks in scenarios fail clearly if neither is installed.

## NAT external connectivity

The NAT node, routes and forwarding are native. For masquerade install
`iptables` or `nft`; without either, the NAT gateway can still route to networks
reachable from the root namespace that have return routes.

## Links look slower or faster than configured

- `delay` is one-way per direction, so symmetric `delay: 5ms` gives about 10 ms
  RTT per link.
- Busy or virtual machines add noise. See [Accuracy](measurement.md#accuracy).
- Changing a link replaces all its parameters: `link h1 s1 delay=5ms` also removes
  an earlier `bw`.

## Scenario check failures

Deploy the same topology with `nanonet up`, run `scenario <file>` in the shell and
look around with `stats` and `<host> ip addr`. If a check fails right after a flow
or link change, set `duration` a little later than the last step to give the
network time to settle.

## Debug logging

Set `RUST_LOG=nanonet=debug` (or `trace`) when running CLI commands to see link
setup and OVSDB details.
