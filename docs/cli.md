# CLI and interactive shell reference

The `nanonet` binary comes from the `nanonet-cli` crate.

## Commands

```text
nanonet up [TOPOLOGY.yaml] [OPTIONS]   Deploy and open the interactive shell
nanonet validate <TOPOLOGY.yaml>       Parse and validate only
nanonet exec <host> -- <cmd...>        Run a command in a deployed host
nanonet list                           Show running and stale topologies
nanonet clean [--force]                Remove resources left by a crash
nanonet run <TOPOLOGY.yaml> [OPTIONS]  Deploy, run scenario, collect artifacts, tear down
nanonet serve [OPTIONS]                Run the HTTP/JSON daemon
nanonet doctor                         Check kernel, capabilities and tools
nanonet upgrade [OPTIONS]              Replace this binary with a release build
nanonet uninstall                      Remove the installed binary
nanonet --rootless <command>           Run a command without root
```

Commands that deploy or enter a lab need root: use `sudo` or `--rootless`.
`nanonet <command> --help` shows the options of each command.

### `nanonet validate`

Parses and validates a YAML topology (including address allocation and
interface-name checks) without root and without changing the kernel.

### `nanonet up`

Deploys a YAML topology or a [template](#templates) and opens the
[interactive shell](#interactive-shell). Leaving the shell tears the topology down.

| Option | Description |
|---|---|
| `--topo <spec>` | Use a [template](#templates) instead of a YAML file |
| `--switch lxbr\|ovs` | Use Linux bridges or Open vSwitch for every switch, replacing the types in the file |
| `--controller <spec>` | OpenFlow controller; see [Controller specifications](#controller-specifications) |
| `--mac` | Sequential MAC addresses |
| `--arp` | Static ARP/NDP entries for all host pairs |
| `--nat` | Add a NAT gateway node `nat0` connected to the first switch |
| `--ipbase <CIDR>` | Override the IPv4 allocation range |
| `--ipbase6 <CIDR>` | Set the IPv6 allocation range |
| `--prefixlen <n>` | Override host prefix length |
| `--link <spec>` | Shape every link the same way, replacing the values in the file, e.g. `bw=10,delay=5ms`. `rev_*` keys are ignored here |
| `--test pingall\|pingpair\|iperf` | Run a test after deployment, then tear down |
| `--no-repl` | Deploy and tear down immediately |
| `--name <name>` | Override the topology name |
| `--clean` | Only remove stale resources, like `nanonet clean`, and exit without deploying |
| `--noecho` | Do not print commands run by `source` |
| `--xterm` | Open an xterm window for every host |

If `sudo` cannot find `nanonet`, see
[Troubleshooting](troubleshooting.md#sudo-nanonet-command-not-found).

### `nanonet exec`

Runs a command in a host of a running lab, from another terminal:

```bash
sudo nanonet exec h1 -- ip addr
sudo nanonet exec h1 -- ping -c 3 10.10.0.2
```

The command is not run through a shell; for pipes and redirection, use
`sh -c '...'`. Node names work as in the shell: `ping h2`. Labs started
with `--rootless` [cannot be reached](operations.md#rootless-mode) with `exec`.

### `nanonet list` and `nanonet clean`

`list` shows running and stale topologies recorded in `/run/nanonet` (or
`NANONET_RUN_DIR`). `clean` removes namespaces, bridges, OVS bridges, NAT
interfaces and states left by crashed runs. It skips topologies whose owning
process is still alive unless `--force` is passed; process start times guard
against PID reuse.

### `nanonet run`

Runs an experiment without interaction:

```bash
sudo nanonet run topology.yaml \
  --scenario scenario.yaml \
  --artifacts /tmp/nanonet-run
```

Options: `--scenario <file>`, `--artifacts <dir>`, `--ipbase <CIDR>`,
`--name <name>`. It deploys, runs the scenario steps/checks, writes artifacts,
prints `PASS` or `FAIL` for each check, tears down and exits non-zero if any
check fails. See [Experiments](experiments.md).

### `nanonet serve`

Runs a daemon that deploys and controls labs through a JSON API. It listens on a
private Unix socket by default; `--listen <address>` with `--token-file <file>`
uses TCP instead. See [HTTP daemon](daemon.md).

### `nanonet doctor`

Checks privileges, user namespaces, directories, cgroup v2, optional tools and the
Open vSwitch socket. Each line is `[ok]`, `[warn]` or `[fail]`. Missing optional
tools are only warnings; the command exits non-zero if something prevents
deployment.

### `nanonet upgrade`

Downloads the latest Linux release binary (or the tag passed with
`--version <tag>`) from GitHub Releases, verifies `SHA256SUMS`, checks that the
downloaded binary runs, and atomically replaces the currently executing
`nanonet` executable. Requires `curl`, `tar`, and `sha256sum` or `shasum`.
`--force` reinstalls the same version. If the binary is in a root-owned
directory such as `/usr/local/bin` (the installer default), run
`sudo nanonet upgrade`.

### `nanonet uninstall`

Removes the currently executing `nanonet` binary. It does not remove running or
stale deployments; run `nanonet clean` before uninstalling if needed. Use `sudo`
if the binary is in a root-owned directory.

### Global `--rootless`

Runs the command inside an unprivileged user namespace, so it needs no root. See
[Rootless mode](operations.md#rootless-mode) for requirements and limits.

## Templates

| Template | Meaning |
|---|---|
| `single,n` | `n` hosts attached to one switch |
| `reversed,n` | `n` hosts attached in reverse order to one switch |
| `linear,k[,n]` | `k` switches in a line with `n` hosts per switch (default 1) |
| `tree,depth,fanout` | Tree of switches with the given depth and fanout |
| `torus,rows,cols` | Torus grid of switches |

## Controller specifications

- `default` / `standalone`: OVS standalone learning (no external controller)
- `none`: no controller configuration
- `remote,ip=127.0.0.1,port=6653` or `remote,target=tcp:127.0.0.1:6653`:
  attach OVS (`fail_mode=secure`)
- `cmd=<command>,ip=...,port=...`: spawn a controller process, wait for its TCP
  target to listen, attach switches and kill it on teardown

Per-switch `controller` fields in YAML override the topology-level controller;
`cmd=` is only available for the whole topology.

Controllers need Open vSwitch switches (`--switch ovs` or
`switch_type: OpenvSwitch`). nanonet warns if a topology-level controller is
configured but some switches are Linux bridges, and rejects a per-switch
controller on a Linux bridge.

`up --test` and `run --scenario` wait up to 12 seconds for the switches to
connect to their controller. OVS only refreshes the connection status about
every 5 seconds, so this can take a few seconds even with a fast controller.

### Datapath IDs

Each Open vSwitch switch gets the same datapath ID (DPID) on every run, so
controller applications can refer to specific switches:

1. the `dpid` field in YAML, if present;
2. otherwise the first number in the switch name (`s1` is
   `0000000000000001`);
3. otherwise, or if that number is taken, the lowest free number.

`nanonet validate`, `nanonet up` and `dpctl show` print them. Two labs that use
the same controller at the same time need different `dpid` values.

## Link parameter specs

Used by `--link`, the shell's `link` command, scenario steps and the daemon:

```text
bw=10,delay=5ms,jitter=1ms,loss=1,corrupt=0.1,reorder=2,duplicate=0.5,max_queue_size=50
```

An optional leading `tc,`, `tclink,`, `netem,` or `link,` token is accepted.
Keys: `bw`/`bandwidth` (Mbps), `delay`, `jitter`, `loss`, `corrupt`, `reorder`,
`duplicate`/`dup`, `max_queue_size`/`max_queue`/`limit`.

Reverse-direction overrides use a `rev_` or `reverse_` prefix and inherit
unspecified symmetric fields:

```text
bw=10,delay=5ms,loss=1,rev_bw=2,rev_delay=25ms
```

See [Link shaping](measurement.md) for what each direction means.

Durations accept `ns`, `us`/`µs`, `ms`, `s`/`sec`; bare numbers mean
milliseconds. Percentages are 0-100.

## Interactive shell

Start a line with a host name to run a command in that host, for example
`h1 ping -c 3 h2`. Commands run through `/bin/sh -c`, so pipes and redirection
work, and node names resolve to their addresses. Each command gets a new shell:
`cd` and variables do not carry over to the next one. For that,
[open a shell inside the host](#open-a-shell-inside-a-host).

Command history is saved in `~/.nanonet_history`.

### Look around

| Command | Description |
|---|---|
| `nodes` | List hosts and switches |
| `net` | Show host addresses, gateways and interfaces |
| `dump` | Show nodes and links |
| `links` / `intfs` / `ports` | List links, interfaces or switch ports |
| `dumpNodeConnections` / `dumpPorts` | Show node connections / switch ports |
| `stats` | Show per-interface byte/packet/error/drop counters |
| `metadata` | Show version, kernel, topology hash and size |

### Run commands in hosts

| Command | Description |
|---|---|
| `<host> <command...>` | Run a command in a host |
| `sendCmd <host> <command...>` | Start a command in the background |
| `pollOutput <host>` | Show new output from a background command |
| `wait` | Wait for all background commands to finish; Ctrl-C stops waiting |
| `waitListening <host> <port> [timeout]` | Wait for a host TCP port to listen; needs `bash` |
| `tcpdump <host> [args...]` | Run tcpdump in a host |
| `xterm [host...]` / `gterm [host...]` | Open terminal windows inside hosts |

### Test and change the network

| Command | Description |
|---|---|
| `pingall [timeout]` | Ping every pair of hosts |
| `pingallfull [timeout]` | Ping every pair of hosts in both directions |
| `pingpair <h1> <h2>` | Ping one pair of hosts |
| `iperf <h1> <h2> [secs]` | TCP throughput test |
| `iperfudp <h1> <h2> [secs]` | UDP throughput test |
| `link <n1> <n2> up\|down` | Enable or disable a link |
| `link <n1> <n2> bw=10,delay=5ms,loss=1` | Replace the link's [parameters](#link-parameter-specs) |
| `link <n1> <n2> clear` | Remove the link's parameters |
| `scenario <file>` | Run a [scenario](experiments.md) |
| `artifacts <dir>` | Save [artifacts](experiments.md#artifacts) |

### Manage Open vSwitch

| Command | Description |
|---|---|
| `dpctl show\|dump-ports [switch]` | Show bridge information |
| `dpctl dump-flows [switch]` | Show OpenFlow flows of one or all switches |
| `dpctl add-flow <switch> <flow>` | Add an OpenFlow flow |
| `dpctl del-flows <switch> [match]` | Delete matching flows, or all of them |
| `ovs-ofctl [options] <command> <switch> [args...]` | Run any `ovs-ofctl` command on a switch |
| `ovs-vsctl show\|list-br\|list-ports\|add-br\|del-br\|add-port\|del-port\|set-controller\|del-controller\|set-fail-mode` | Manage bridges and ports |
| `ovs-vsctl set port <port> tag=<id> trunks=<a,b>` | Set the VLAN tag or trunks of a port (`none` removes them) |

See [OpenFlow flows](#openflow-flows) and [Open vSwitch names](#open-vswitch-names).

### Control the shell

| Command | Description |
|---|---|
| `sh <command...>` | Run a command on your machine, outside the hosts |
| `source <file>` | Run shell commands from a file |
| `time` / `noecho` | Toggle command timing / sourced-command echo |
| `help` | Show command help |
| `exit` / `quit` / Ctrl-D | Remove the topology and exit |

Ctrl-C stops the current command and returns to the prompt; the topology,
background commands, terminals and spawned controllers keep running. When input
is not a terminal (for example a piped script), Ctrl-C tears down and exits.

### Open vSwitch names

`dpctl` and `ovs-ofctl` take switch names from the topology, such as `s1`.
`ovs-vsctl` works on Open vSwitch directly and needs the real names, which have a
[prefix per lab](benchmarks.md#running-labs-side-by-side): `ovs-vsctl list-br`
shows bridges and `ports` shows ports.

```text
nanonet> ports
s1         1:n19ef7-s1-eth1 2:n19ef7-s1-eth2
nanonet> ovs-vsctl set port n19ef7-s1-eth1 tag=10
```

### OpenFlow flows

`dpctl` flow commands and `ovs-ofctl` need the `ovs-ofctl` tool, which comes
with Open vSwitch. They take switch names from the topology:

```text
nanonet> dpctl del-flows s1
nanonet> dpctl add-flow s1 priority=10,in_port=1,actions=output:2
nanonet> dpctl add-flow s1 priority=10,in_port=2,actions=output:1
nanonet> dpctl dump-flows s1
nanonet> ovs-ofctl dump-ports s1
```

- Port numbers are the ones shown by `ports`: `2:n19ef7-s1-eth2` is port 2.
- Quote flows that contain spaces.
- Without a controller, switches start with one `actions=NORMAL` flow that makes
  them learning switches. `dpctl del-flows s1` removes it too, so the switch
  drops everything until you add flows.
- OVS can take a moment to apply flow changes to traffic it has just seen. In
  scripts, retry the first packet instead of relying on it.

### Open a shell inside a host

Run a shell as the host command to work inside a host in the same terminal,
without opening an `xterm` window:

```text
nanonet> h1 bash
# hostname -I
10.10.0.1
# exit
nanonet>
```

`exit` returns to nanonet with the topology still running. The shell shows its
usual prompt; to see which host you are in, set one:

```text
nanonet> h1 PS1='h1# ' bash --norc
h1#
```

To have shells in several hosts at once, leave nanonet running and use `exec`
from other terminals:

```bash
sudo nanonet exec h1 -- bash
```

Only the network and `/etc/hosts` are specific to the host. Files, users and
processes are those of your machine, so with `sudo` the shell is a root shell on
your real filesystem.

## Environment variables

Normal use does not need these variables. They also apply to programs that use the
[Rust library](library.md).

| Variable | Description | Default |
|---|---|---|
| `NANONET_NETNS_DIR` | Directory for host namespaces | `/run/netns` |
| `NANONET_RUN_DIR` | Directory for state files | `/run/nanonet` |
| `NANONET_CGROUP_DIR` | Existing cgroup v2 directory for [CPU limits](operations.md#cpu-limits) | `/sys/fs/cgroup/nanonet`, created if needed |
| `NANONET_OVS_DB_SOCK` | Open vSwitch database socket | `/var/run/openvswitch/db.sock`, then `/run/openvswitch/db.sock` |
| `RUST_LOG` | Log filter of the `nanonet` command, such as `nanonet=debug` | |
