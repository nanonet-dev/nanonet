# Getting started

This guide installs nanonet, deploys a small network and explores it from the
interactive shell.

## Install

```bash
curl -fsSL https://nanonet.dev/install.sh | sh
```

The installer downloads the Linux binary for x86-64 or ARM64, verifies its
checksum and installs it to `/usr/local/bin`, asking for your `sudo` password if
needed. Without `sudo` access it uses `~/.local/bin`. Set `NANONET_INSTALL_DIR`
to choose another directory, or `NANONET_VERSION=vX.Y.Z` to pin a release.

Or build it with Cargo (Rust 1.95+):

```bash
cargo install nanonet-cli                  # from crates.io
cargo install --path crates/nanonet-cli    # from a checkout
```

To use nanonet from your own Rust project instead, see the
[Rust library guide](library.md).

### Requirements

- A Linux kernel with network namespaces, veth, bridges, `netem` and `htb`.
  Mainstream distributions include them.
- Root to deploy, or [rootless mode](operations.md#rootless-mode).
- `ping` for the ping tests. Other tools are only needed for some features:

| Tool | Needed for |
|---|---|
| `iperf` or `iperf3` | Throughput tests |
| `tcpdump` | Packet captures |
| `xterm` | Terminal windows for hosts |
| Open vSwitch | `OpenvSwitch` switches, VLANs, controllers and OpenFlow |
| `iptables` or `nft` | Internet access through `--nat` |

Check your machine with:

```bash
nanonet doctor
```

## Create a topology

Save this as `topology.yaml`:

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

This describes two hosts, `h1` and `h2`, connected through the switch `s1`. The
link between `h1` and `s1` is limited to 10 Mbps and delays packets by 5 ms, give
or take 1 ms, in each direction. The other link is unrestricted.

Check the file. This needs no root and changes nothing on your machine:

```bash
nanonet validate topology.yaml
```

The [YAML reference](yaml-reference.md) lists every field.

## Deploy it

```bash
sudo nanonet up topology.yaml
```

```text
*** deployed 2 host(s), 1 bridge(s), 2 link(s)
*** Nanonet interactive shell. Type 'help' for commands.
nanonet>
```

If `sudo` cannot find `nanonet`, see
[Troubleshooting](troubleshooting.md#sudo-nanonet-command-not-found). To deploy
without root, use `nanonet --rootless up topology.yaml`.

## Explore it

Look around and test connectivity:

```text
nanonet> net
h1         10.10.0.1/24         h1-eth0
h2         10.10.0.2/24         h2-eth0

nanonet> pingall
*** Ping: testing all host pairs
*** Results: 1/1 passed
```

Start a line with a host name to run a command inside that host. Hosts can reach
each other by name:

```text
nanonet> h1 ping -c 3 h2
nanonet> h1 ip addr
nanonet> h1 bash              # a shell inside h1; `exit` returns here
```

The round trip takes about 10 ms: 5 ms in each direction. Change the link while
the network is running and ping again:

```text
nanonet> link h1 s1 delay=50ms,loss=1
nanonet> link h1 s1 down
nanonet> link h1 s1 up
nanonet> link h1 s1 clear     # remove all limits
```

Run a server in the background and connect to it from the other host:

```text
nanonet> sendCmd h1 python3 -m http.server 8000
nanonet> waitListening h1 8000
nanonet> h2 curl -sI http://h1:8000/
nanonet> pollOutput h1
```

`exit` or Ctrl-D leaves the shell and removes everything that was deployed. The
[shell reference](cli.md#interactive-shell) lists all commands.

### From another terminal

While the lab is running, `exec` runs a command in one of its hosts:

```bash
sudo nanonet exec h1 -- ping -c 3 h2
sudo nanonet exec h1 -- bash
```

This does not work for labs started with `--rootless`; see
[Rootless mode](operations.md#rootless-mode).

## Test without the shell

`--test` deploys, runs one test and tears down. The exit code tells whether it
passed, so it fits in scripts and CI:

```bash
sudo nanonet up topology.yaml --test pingall
sudo nanonet up topology.yaml --test iperf
```

## Skip the YAML file

Templates create common topologies directly:

```bash
sudo nanonet up --topo single,4                 # 4 hosts on one switch
sudo nanonet up --topo linear,3,2               # 3 switches in a line, 2 hosts each
sudo nanonet up --topo tree,2,2 --test pingall
sudo nanonet up --topo single,3 --nat           # with Internet access
```

See [Templates](cli.md#templates) for all of them and [`nanonet up`](cli.md#nanonet-up)
for more options.

## Next steps

- [Experiments](experiments.md): change the network on a schedule and check the
  results.
- [Rust library](library.md): do all of this from code.
- [HTTP daemon](daemon.md): control labs from other programs.
- [`examples/`](../examples): ready-to-run topologies and Rust programs.
