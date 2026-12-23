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

## CPU limits

`cpu` on a host caps the CPU time of all its processes together, so one busy
host cannot starve the others:

```yaml
nodes:
  - name: h1
    ip: 10.0.0.1
    cpu: 0.5    # half of one CPU
```

- The unit is CPUs, not a fraction of the whole machine.
- Limits also apply to commands started with `nanonet exec`.
- The limit is a quota per 100 ms. A host that uses it up pauses until the next
  period, which shows up as latency spikes of up to about 100 ms.
- Limits do not reserve CPU: keep the sum below what the machine has. Packet
  forwarding done by the kernel is not reliably charged to the host.

With root, nanonet uses `/sys/fs/cgroup/nanonet`, which stays (empty) after
teardown. Without the required access, deployment fails instead of running the
host unlimited.

`--rootless` needs a cgroup delegated to your user. With systemd:

```bash
systemd-run --user --scope -p Delegate=yes sh -c '
  cg=/sys/fs/cgroup$(cut -d: -f3 /proc/self/cgroup)
  mkdir "$cg/main" && echo $$ > "$cg/main/cgroup.procs"
  export NANONET_CGROUP_DIR="$cg"
  exec "$@"' sh nanonet --rootless up topology.yaml
```

The shell first moves itself to `main` because a cgroup that contains processes
cannot pass controllers on to its children. The same applies in containers:
point `NANONET_CGROUP_DIR` at a writable cgroup without processes of its own.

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

`packaging/nanonet.service` starts `nanonet serve` on its Unix socket with
`CAP_NET_ADMIN` and `CAP_SYS_ADMIN`. See [`daemon.md`](daemon.md) for the API.

## Editor schema

`schema/nanonet-topology.schema.json` describes the YAML topology format
(nodes, links, directional `reverse` shaping, traffic-control fields and
addressing). Point editors or CI validators at it for completion and
validation. `nanonet validate <file>` remains the authoritative semantic check.

## CI

`.github/workflows/ci.yml` runs formatting, clippy, workspace tests (including
Open vSwitch), the user-namespace integration suite, the CPU limit test and a
release build. Releases run the same checks first.
