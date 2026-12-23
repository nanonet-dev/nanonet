# Getting started

This guide deploys a first topology, explores it through the interactive shell,
runs built-in templates/tests and explains how to reach a running host from
another terminal.

## Install

Install the prebuilt CLI without Rust or Cargo:

```bash
curl -fsSL https://nanonet.dev/install.sh | sh
```

The installer supports Linux release binaries, verifies `SHA256SUMS`, and
installs to `/usr/local/bin`, asking for your `sudo` password if needed. Without
`sudo` access it falls back to `~/.local/bin`.
Override the destination with `NANONET_INSTALL_DIR` or pin a release with
`NANONET_VERSION=v0.1.5`.

Or install the CLI with Cargo (it installs the `nanonet` binary):

```bash
cargo install nanonet-cli
# or from a checkout
cargo install --path crates/nanonet-cli
```

Use the Rust library in a project with:

```bash
cargo add nanonet
```

Requirements:

- Linux with network namespaces, veth, Linux bridges, `netem` and `htb`.
- Rust 1.85+ (edition 2024) when building from source.
- `CAP_NET_ADMIN` and `CAP_SYS_ADMIN` for deployment, or `--rootless` on
  kernels with unprivileged user and network namespaces.
- Optional: `ping` (`iputils-ping`), `iperf` or `iperf3`, Open vSwitch
  (`ovsdb-server`, `ovs-vswitchd`), `xterm`, `tcpdump`, and `iptables`/`nft`
  for NAT masquerade.

`nanonet validate` does not touch the kernel and does not require root.
`nanonet doctor` checks capabilities, directories, user namespaces and optional
tools before you deploy. Update the installed binary with
`sudo nanonet upgrade` or remove it with `sudo nanonet uninstall` (omit `sudo` if
it is in a directory you own).

## Create a topology

Create `topology.yaml`:

```yaml
name: my-lab
ipbase: 10.10.0.0/16

nodes:
  - name: h1
    type: Host
    ip: 10.10.0.1
    subnet_mask: 24

  - name: h2
    type: Host
    ip: 10.10.0.2
    subnet_mask: 24

  - name: s1
    type: Switch
    switch_type: LinuxBridge

links:
  - node_a: h1
    node_b: s1
    bw: 10          # Mbps
    delay: 5ms
    jitter: 1ms
    max_queue_size: 100

  - node_a: h2
    node_b: s1
```

This creates:

- `h1` and `h2` as isolated network namespaces.
- `s1` as a Linux bridge in the root namespace.
- Two veth pairs with host interfaces `h1-eth0` / `h2-eth0`.
- An HTB + netem hierarchy on both endpoints of `h1 <-> s1`: 10 Mbps with 5 ms
  one-way delay per direction, 1 ms jitter and a 100-packet limit.

See the [YAML reference](yaml-reference.md) for every field and
[Shaping & measurement](measurement.md) for direction semantics.

## Validate

```bash
nanonet validate topology.yaml
```

Validation parses the YAML, allocates missing addresses and checks interface
names, link parameters, duplicates and VLAN/forwarding settings without
changing the kernel.

## Deploy

Deployment needs root:

```bash
sudo nanonet up topology.yaml
```

If `sudo` reports `nanonet: command not found`, for example after
`cargo install`, use `sudo "$(command -v nanonet)" ...` instead. See
[Troubleshooting](troubleshooting.md).

You get an interactive shell:

```text
*** deployed 2 host(s), 1 bridge(s), 2 link(s)
*** Nanonet interactive shell. Type 'help' for commands.
nanonet>
```

To deploy without the shell and tear down immediately:

```bash
sudo nanonet up topology.yaml --no-repl
```

To deploy without root inside a user namespace:

```bash
nanonet --rootless up topology.yaml
```

Rootless mode re-executes under `unshare -Urmn` and uses per-UID temporary
directories unless `NANONET_NETNS_DIR` / `NANONET_RUN_DIR` are set. See
[Operations & packaging](operations.md).

## Use the interactive shell

```text
nanonet> nodes
hosts:    h1 h2
switches: s1

nanonet> net
h1         10.10.0.1/24          h1-eth0
h2         10.10.0.2/24          h2-eth0

nanonet> h1 ping -c 3 10.10.0.2
nanonet> pingall
nanonet> pingpair h1 h2
nanonet> iperf h1 h2 2

nanonet> link h1 s1 delay=50ms,loss=1
nanonet> link h1 s1 delay=5ms,rev_delay=25ms
nanonet> link h1 s1 down
nanonet> link h1 s1 up
nanonet> link h1 s1 clear

nanonet> sendCmd h1 python3 -m http.server 8000
nanonet> waitListening h1 8000
nanonet> pollOutput h1
nanonet> wait

nanonet> stats
nanonet> dumpNodeConnections
nanonet> h1 ip addr
nanonet> h1 bash              # shell inside h1; `exit` returns here
nanonet> ovs-vsctl show
nanonet> exit
```

Leaving the shell tears the topology down and removes namespaces, bridges,
veths and state files. Host commands are interpreted with `/bin/sh -c` inside
the host namespace, so pipes, redirection and shell syntax work. There is no
persistent shell per host, but `h1 bash` opens one in the same terminal; see
[Open a shell inside a host](cli.md#open-a-shell-inside-a-host). See the
[CLI & shell reference](cli.md) for all commands.

## Templates and one-shot tests

Built-in templates: `single,n`, `reversed,n`, `linear,k[,n]`, `tree,depth,fanout`
and `torus,rows,cols`.

```bash
# Templates and automatic tests
sudo nanonet up --topo single,4 --test pingall
sudo nanonet up --topo linear,3,2 --ipbase 10.20.0.0/16

# Deploy, test and tear down automatically
sudo nanonet up topology.yaml --test pingall
sudo nanonet up topology.yaml --test iperf
sudo nanonet up topology.yaml --no-repl

# Open vSwitch with a remote controller
sudo nanonet up --topo single,3 --switch ovs \
  --controller remote,ip=127.0.0.1,port=6653 --test pingall

# IPv6 automatic addressing, sequential MACs and static ARP
sudo nanonet up topology.yaml \
  --ipbase6 fd00:1::/64 --mac --arp

# NAT gateway connected to the first switch
sudo nanonet up --topo single,3 --nat
```

All `up` options are listed in the [CLI reference](cli.md).

## Query a running host from another terminal

```bash
sudo nanonet exec h1 -- ip addr
sudo nanonet exec h1 -- ping -c 3 10.10.0.2
```

`exec` enters the namespace with `setns` directly (it does not invoke
`ip netns exec`). It resolves hosts deployed with custom `NANONET_NETNS_DIR`
directories from state files.

## Next steps

- Run scripted experiments and assertions with `nanonet run`:
  [Experiments & scenarios](experiments.md) and
  [`examples/scenario.yaml`](../examples/scenario.yaml).
- Automate labs over HTTP: [HTTP daemon API](daemon.md).
- Build topologies in Rust: [Rust library guide](library.md).
- Measure and validate shaping: [Shaping & measurement](measurement.md).
