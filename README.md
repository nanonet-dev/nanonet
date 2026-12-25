<p align="center">
  <img src="https://raw.githubusercontent.com/nanonet-dev/nanonet/refs/heads/main/assets/nanonet.svg" alt="nanonet logo" width="120">
</p>

<h1 align="center">nanonet</h1>

<p align="center">
  <strong>A lightweight, native Linux network emulator written in Rust.</strong><br>
  Describe hosts, switches and links in YAML or Rust, deploy them on the Linux kernel,<br>
  and test how your network behaves.
</p>

<p align="center">
  <a href="https://github.com/nanonet-dev/nanonet/releases"><img alt="Latest release" src="https://img.shields.io/github/v/release/nanonet-dev/nanonet?style=flat-square"></a>
  <a href="https://crates.io/crates/nanonet-cli"><img alt="crates.io" src="https://img.shields.io/crates/v/nanonet-cli?style=flat-square"></a>
  <a href="https://github.com/nanonet-dev/nanonet/actions/workflows/ci.yml"><img alt="CI status" src="https://img.shields.io/github/actions/workflow/status/nanonet-dev/nanonet/ci.yml?branch=main&style=flat-square&label=build"></a>
  <img alt="Platform: Linux" src="https://img.shields.io/badge/platform-linux-blue?style=flat-square">
  <a href="https://github.com/nanonet-dev/nanonet/blob/main/LICENSE"><img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-blue?style=flat-square"></a>
</p>

<p align="center">
  <img src="https://raw.githubusercontent.com/nanonet-dev/nanonet/refs/heads/main/assets/nanonet-terminal.svg" alt="nanonet terminal session: validate a topology, deploy one, ping between all hosts and open a shell inside a host" width="880">
</p>

> **Beta:** APIs and topology formats may still change between releases.

## Install

nanonet runs on Linux (x86-64 and ARM64, any distribution):

```bash
curl -fsSL https://nanonet.dev/install.sh | sh
```

The installer verifies the binary's SHA-256 checksum and installs it to
`/usr/local/bin`, asking for your `sudo` password if needed.

With Cargo (Rust 1.95+):

```bash
cargo install nanonet-cli   # the `nanonet` command
cargo add nanonet           # the Rust library, for your own project
```

Check that your machine is ready, and upgrade or uninstall at any time:

```bash
nanonet doctor
sudo nanonet upgrade
sudo nanonet uninstall
```

## First run

Create `topology.yaml`, with two hosts connected through a switch:

```yaml
name: my-lab
ipbase: 10.10.0.0/16

nodes:
  - { name: h1, type: Host }
  - { name: h2, type: Host }
  - { name: s1, type: Switch, switch_type: LinuxBridge }

links:
  - { node_a: h1, node_b: s1, bw: 10, delay: 5ms }   # 10 Mbps, 5 ms
  - { node_a: h2, node_b: s1 }
```

```bash
nanonet validate topology.yaml                  # no root needed
sudo nanonet up topology.yaml --test pingall    # deploy, test and tear down
sudo nanonet up topology.yaml                   # deploy and open a shell
```

In the shell, try `pingall`, `h1 ping -c 3 h2` or `h1 bash`. `exit` tears
everything down.

Deploying needs root. Where unprivileged user namespaces are enabled, you can
use `nanonet --rootless up topology.yaml` instead. If `sudo` cannot find
`nanonet`, see [Troubleshooting](docs/troubleshooting.md).

## What it does

- **Topologies as YAML or code:** a YAML format with a JSON schema, a Rust API,
  and `single`, `linear`, `tree` and `torus` templates.
- **Native networking:** network namespaces, Linux bridges and Open vSwitch, with
  VLANs, IPv6, routing and NAT. It talks to the kernel directly instead of
  running `ip` or `tc`.
- **Realistic links:** bandwidth, delay, jitter, loss, corruption, reordering and
  duplication, with different values per direction.
- **Repeatable experiments:** timed scenarios with ping, latency, loss and
  throughput checks, packet captures and saved artifacts.
- **Clean teardown:** everything is removed on exit, and `nanonet clean` recovers
  from crashes.
- **Automation:** a non-interactive `run` command, an HTTP/JSON daemon and a
  rootless mode for CI.

## Documentation

| Document | Contents |
|---|---|
| [Getting started](docs/getting-started.md) | Requirements, first deployment, shell, templates and tests |
| [YAML reference](docs/yaml-reference.md) | Nodes, links, addressing and shaping |
| [CLI and shell](docs/cli.md) | Every command, option and shell command |
| [Rust library](docs/library.md) | Building and controlling topologies from Rust |
| [Experiments](docs/experiments.md) | Scenarios, checks, captures and artifacts |
| [HTTP daemon](docs/daemon.md) | JSON API to control labs remotely |
| [Operations](docs/operations.md) | Rootless mode, containers, systemd and CI |
| [Architecture](docs/architecture.md) | How nanonet uses the kernel and Open vSwitch |
| [Shaping and measurement](docs/measurement.md) | Link direction semantics and accuracy |
| [Benchmarks](docs/benchmarks.md) | Deployment speed and running labs side by side |
| [Compatibility](docs/compatibility.md) | Supported features and limitations |
| [Troubleshooting](docs/troubleshooting.md) | Common errors and fixes |

Full index: [docs/index.md](docs/index.md). Ready-to-run topologies and
scenarios are in [`examples/`](examples), and Rust programs in
[`examples/rust/`](examples/rust).

## Contact

[contact@nanonet.dev](mailto:contact@nanonet.dev)

## Development

```bash
cargo build
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

See [Development](docs/development.md) for the project layout, integration tests
and release process.

## License

Released under the [MIT License](LICENSE).
