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
nanonet serve [--listen ADDR]          Run the HTTP/JSON control-plane daemon
nanonet doctor                         Check kernel, capabilities and tools
nanonet upgrade [--version TAG] [--force]  Replace this binary with a release build
nanonet uninstall                      Remove the installed binary
nanonet --rootless <command>           Re-exec inside an unprivileged user namespace
```

### `nanonet validate`

Parses and validates a YAML topology (including address allocation and
interface-name checks) without root and without changing the kernel.

### `nanonet up`

Deploys a YAML topology or built-in template and opens the interactive shell.

| Option | Description |
|---|---|
| `--topo <spec>` | Build a template instead of a YAML file: `single,n`, `reversed,n`, `linear,k[,n]`, `tree,depth,fanout`, `torus,rows,cols` |
| `--switch lxbr\|ovs` | Switch backend (`linuxbridge` default, `openvswitch`) |
| `--controller <spec>` | `none`, `default`/`standalone`, `remote,ip=...,port=...`, `cmd=...` |
| `--mac` | Sequential MAC addresses |
| `--arp` | Static ARP/NDP entries for all host pairs |
| `--nat` | Add a NAT gateway node `nat0` connected to the first switch |
| `--ipbase <CIDR>` | Override the IPv4 allocation range |
| `--ipbase6 <CIDR>` | Set the IPv6 allocation range |
| `--prefixlen <n>` | Override host prefix length |
| `--link <spec>` | Default link parameters, e.g. `tc,bw=10,delay=5ms,loss=1` |
| `--test pingall\|pingpair\|iperf` | Run a test after deployment, then tear down |
| `--no-repl` | Deploy and tear down immediately |
| `--name <name>` | Override the topology name |
| `--clean` | Clean stale resources before deploying |
| `--noecho` | Start with command echo disabled |
| `--xterm` | Open an xterm window for every host |

If `nanonet` is installed under `~/.cargo/bin` or `~/.local/bin` and `sudo` cannot find it, run it
as `sudo "$(command -v nanonet)" ...`.

### `nanonet exec`

Runs an argv command in an already-deployed host namespace using `setns`
directly (no `ip netns exec` wrapper). The host namespace is resolved through
state files, so deployments using custom `NANONET_NETNS_DIR` are reachable from
another terminal:

```bash
sudo nanonet exec h1 -- ip addr
sudo nanonet exec h1 -- ping -c 3 10.10.0.2
```

### `nanonet list` and `nanonet clean`

`list` shows running and stale topologies recorded in `/run/nanonet` (or
`NANONET_RUN_DIR`). `clean` removes namespaces, bridges, OVS bridges, NAT
interfaces and states left by crashed runs. It skips topologies whose owning
process is still alive unless `--force` is passed; process start times guard
against PID reuse.

### `nanonet run`

Non-interactive experiment runner:

```bash
nanonet run topology.yaml \
  --scenario scenario.yaml \
  --artifacts /tmp/nanonet-run
```

Options: `--scenario <file>`, `--artifacts <dir>`, `--ipbase <CIDR>`,
`--name <name>`. It deploys, runs the scenario steps/checks, writes artifacts,
prints PASS/FAIL lines for each check, tears down and exits non-zero if any
check fails. See [Experiments & scenarios](experiments.md).

### `nanonet serve`

Runs the HTTP/JSON control plane: host/lab deploy, exec, link changes,
scenarios, stats, artifacts and teardown. It listens on a private Unix socket by
default; `--listen <address>` with `--token-file <file>` uses TCP instead. See
[HTTP daemon API](daemon.md) for
endpoints and request examples.

### `nanonet doctor`

Prints `[ok]` / `[warn]` / `[fail]` checks for kernel release, capabilities,
user namespaces, namespace/state directory writability, `ip_forward`, cgroup v2,
optional tools and the OVSDB socket. Missing deployment prerequisites fail;
optional tools only warn.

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

`nanonet --rootless <command>` re-executes inside `unshare -Urmn`, sets
per-UID temporary `NANONET_NETNS_DIR` / `NANONET_RUN_DIR` unless already set and
prevents recursive re-execution. See [Operations & packaging](operations.md).

## Templates

| Template | Meaning |
|---|---|
| `single,n` | `n` hosts attached to one switch |
| `reversed,n` | `n` hosts attached in reverse order to one switch |
| `linear,k,n` | `k` switches in a line with `n` hosts per switch (default `n=1`) |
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

Used by `--link`, REPL `link`, scenario steps and the daemon `links` endpoint:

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

Durations accept `ns`, `us`/`µs`, `ms`, `s`/`sec`; bare numbers mean
milliseconds. Percentages are 0-100.

## Interactive shell

Host commands are `/<host> <command...>` and are interpreted with `/bin/sh -c`
inside the host namespace, so pipes, redirection and shell syntax work. There is
no persistent shell per host.

| Command | Description |
|---|---|
| `nodes` | List hosts and switches |
| `net` | Show host addresses, gateways and interfaces |
| `dump` | Show nodes and links |
| `links` / `intfs` / `ports` | List links, interfaces or switch ports |
| `dumpNodeConnections` / `dumpPorts` | Show node connections / switch ports |
| `stats` | Show per-interface byte/packet/error/drop counters |
| `metadata` | Show version, kernel, topology hash and topology counts |
| `artifacts <dir>` | Write metadata, topology, stats and host diagnostics |
| `scenario <file>` | Run a timed scenario with assertions |
| `pingall [timeout]` | Ping every pair of hosts |
| `pingallfull [timeout]` | Ping every ordered pair of hosts |
| `pingpair <h1> <h2>` | Ping one pair of hosts |
| `iperf <h1> <h2> [secs]` | TCP throughput test |
| `iperfudp <h1> <h2> [secs]` | UDP throughput test |
| `link <n1> <n2> up\|down` | Enable or disable a link |
| `link <n1> <n2> bw=10,delay=5ms,loss=1` | Replace link shaping (supports `rev_*` overrides) |
| `link <n1> <n2> clear` | Remove link shaping |
| `<host> <command...>` | Run a command inside a host namespace |
| `sendCmd <host> <command...>` | Start a command in the background |
| `pollOutput <host>` | Show new output from a background command |
| `wait` | Wait for background commands to finish |
| `xterm [host...]` / `gterm [host...]` | Open terminal windows inside hosts |
| `tcpdump <host> [args...]` | Run tcpdump inside a host namespace |
| `waitListening <host> <port> [timeout]` | Wait for a host TCP port to listen |
| `ovs-vsctl show\|list-br\|list-ports\|add-br\|del-br\|add-port\|del-port\|set-controller\|del-controller\|set-fail-mode` | Manage OVS through OVSDB |
| `ovs-vsctl set port <port> tag=<id> trunks=<a,b>` | Configure OVS VLAN tag/trunks (`none`/`clear` removes) |
| `dpctl show\|dump-ports [switch]` | Show OVS bridge information |
| `dpctl dump-flows [switch]` | Show OpenFlow flows of one or all OVS switches |
| `dpctl add-flow <switch> <flow>` | Add an OpenFlow flow |
| `dpctl del-flows <switch> [match]` | Delete matching flows, or all of them |
| `ovs-ofctl [options] <command> <switch> [args...]` | Run any `ovs-ofctl` command on a switch |
| `sh <command...>` | Run a command in the root namespace |
| `source <file>` | Execute a list of REPL commands |
| `time` / `noecho` | Toggle command timing / sourced-command echo |
| `help` | Show command help |
| `exit` / `quit` / Ctrl-D | Tear down and exit |

Ctrl-C stops the current command and returns to the prompt; the topology,
background commands, terminals and spawned controllers keep running. When input
is not a terminal (for example a piped script), Ctrl-C tears down and exits.

Leaving the nanonet shell tears down the topology and removes namespaces,
bridges, veths, OVS bridges, controllers and state files.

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

- Port numbers are the ones shown by `ports`: `s1-eth2` is port 2.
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

## Environment overrides

- `NANONET_NETNS_DIR`: base namespace directory (default `/run/netns`)
- `NANONET_RUN_DIR`: state directory (default `/run/nanonet`)
- `NANONET_OVS_DB_SOCK`: OVSDB socket path (default
  `/var/run/openvswitch/db.sock`, fallback `/run/openvswitch/db.sock`)
- `NANONET_ROOTLESS`: internal marker set by `--rootless`
- `RUST_LOG`: tracing filter for diagnostics (e.g. `RUST_LOG=nanonet=debug`)
