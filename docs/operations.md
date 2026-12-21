# Operations, packaging and rootless use

## Preflight checks

Run `nanonet doctor` before deploying on a new machine. It reports:

- kernel release and effective `CAP_NET_ADMIN` / `CAP_SYS_ADMIN`;
- availability of unprivileged user and network namespaces;
- writability of the namespace and state directories;
- `ip_forward` and cgroup v2 availability;
- optional tools (`ping`, `iperf`/`iperf3`, `tcpdump`, OVS binaries, `xterm`,
  `iptables`/`nft`) and the OVSDB socket.

Missing optional tools are warnings; missing deployment prerequisites are
failures and make the command exit non-zero.

## Rootless mode

Add the global `--rootless` flag to any deployment command:

```bash
nanonet --rootless up examples/topology.yaml
nanonet --rootless run examples/topology.yaml --scenario examples/scenario.yaml
```

nanonet re-executes itself inside `unshare -Urmn` and defaults
`NANONET_NETNS_DIR` / `NANONET_RUN_DIR` to temporary per-UID directories unless
they are already set. This requires a kernel with unprivileged user and network
namespaces enabled. Not every feature is available in a user namespace:
external OVS daemons and root-namespace NAT/forwarding may need real
privileges.

## Container image

A multi-stage `Dockerfile` builds the release binary and runs it on Debian slim
with `ping`, `iperf3` and `tcpdump` installed:

```bash
docker build -t nanonet .
docker run --rm --privileged -v "$PWD/examples:/examples" nanonet \
  up /examples/topology.yaml --test pingall
```

`--privileged` (or equivalent capabilities and a writable `/run`) is required
to create namespaces, veth pairs, bridges and qdiscs.

## Daemon service

`packaging/nanonet.service` starts `nanonet serve --listen 127.0.0.1:8080` with
`CAP_NET_ADMIN` and `CAP_SYS_ADMIN`. See [`daemon.md`](daemon.md) for the API.

## Editor schema

`schema/nanonet-topology.schema.json` describes the YAML topology format
(nodes, links, directional `reverse` shaping, traffic-control fields and
addressing). Point editors or CI validators at it for completion and
validation. `nanonet validate <file>` remains the authoritative semantic check.

## CI

`.github/workflows/ci.yml` runs formatting, clippy, workspace tests, the
user-namespace integration suite and a release build.
