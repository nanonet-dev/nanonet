# Operations

## Preflight checks

Run [`nanonet doctor`](cli.md#nanonet-doctor) before deploying on a new machine. It
exits non-zero if something prevents deployment. Run it the way you will deploy,
with or without `sudo`, because the results differ.

## Rootless mode

`--rootless` deploys without root:

```bash
nanonet --rootless up examples/topologies/basic.yaml
nanonet --rootless run examples/topologies/basic.yaml --scenario examples/scenarios/link-impairment.yaml
```

nanonet restarts itself in a new user namespace with `unshare -Urmn` and keeps its
files in a temporary directory per user, unless `NANONET_NETNS_DIR` and
`NANONET_RUN_DIR` are set. The kernel must allow unprivileged user namespaces;
`nanonet doctor` checks this.

Each rootless command gets a new, separate namespace, which has some consequences:

- `nanonet exec` cannot enter a rootless lab from another terminal. Use
  `h1 bash`, `xterm h1` or `sendCmd` in the lab's own shell.
- The lab is cut off from your real network, so `--nat` gives no Internet access.
- The system's Open vSwitch cannot be used. Point `NANONET_OVS_DB_SOCK` at one
  running in the same namespace instead.
- CPU limits need a delegated cgroup, as described below.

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
  up /examples/topologies/basic.yaml --test pingall
```

`--privileged` (or equivalent capabilities and a writable `/run`) is required
to create namespaces, veth pairs, bridges and qdiscs. The image has no `ip` command,
so `h1 ip addr` and the per-host files in artifacts need `iproute2` added to it.

## systemd service

[`packaging/nanonet.service`](../packaging/nanonet.service) runs the
[HTTP daemon](daemon.md) on its default Unix socket. It expects the binary in
`/usr/local/bin`. From a checkout:

```bash
sudo install -m 0644 packaging/nanonet.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now nanonet
```

## Editor schema

[`schema/nanonet-topology.schema.json`](../schema/nanonet-topology.schema.json)
gives editors completion and error checking for topology files. With the YAML
language server, used by VS Code and others, add this as the first line of a file:

```yaml
# yaml-language-server: $schema=https://raw.githubusercontent.com/nanonet-dev/nanonet/main/schema/nanonet-topology.schema.json
```

The schema does not catch everything: `nanonet validate` has the final word.

## CI pipelines

`nanonet run` and `nanonet up --test` exit non-zero on failure, so they work as test
steps. For example, in GitHub Actions:

```yaml
- run: curl -fsSL https://nanonet.dev/install.sh | sh
- run: sudo nanonet run topology.yaml --scenario scenario.yaml --artifacts results
```

The runner needs `ping`, plus `iperf` for throughput checks and `tcpdump` for
captures.
