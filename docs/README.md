# nanonet documentation

nanonet builds virtual networks on Linux. Hosts are network namespaces, switches
are Linux bridges or Open vSwitch bridges, and links are veth pairs with optional
bandwidth, delay and loss.

New here? Start with [Getting started](getting-started.md).

## Guides

| Page | Contents |
|---|---|
| [Getting started](getting-started.md) | Install nanonet, deploy a first topology and explore it |
| [Experiments](experiments.md) | Timed scenarios, pass/fail checks, captures and artifacts |
| [Rust library](library.md) | Build networks from Rust, run programs in them and write tests |
| [HTTP daemon](daemon.md) | Control labs through a JSON API |
| [Operations](operations.md) | Rootless mode, CPU limits, containers, systemd and CI |
| [Troubleshooting](troubleshooting.md) | Common errors and fixes |

## Reference

| Page | Contents |
|---|---|
| [YAML topologies](yaml-reference.md) | Every field for nodes, links and addressing |
| [CLI and shell](cli.md) | Every command, option and shell command |
| [Link shaping](measurement.md) | What delay and bandwidth mean per direction, and accuracy |
| [Compatibility](compatibility.md) | Coming from Mininet, and limitations |

## Internals

| Page | Contents |
|---|---|
| [Architecture](architecture.md) | How nanonet uses the kernel and Open vSwitch |
| [Performance and isolation](benchmarks.md) | Measuring deployment time; running labs side by side |
| [Development](development.md) | Project layout, tests and releases |

## Examples

[`examples/`](../examples) has ready-to-run topologies, scenarios and
[Rust programs](../examples/rust), with instructions to run them.
