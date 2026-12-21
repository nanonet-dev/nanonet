# Development and releases

## Project layout

```text
nanonet/
├── assets/                      # Design assets
├── crates/
│   ├── nanonet-core/            # Library published as `nanonet`
│   │   ├── src/topology.rs      # Blueprint, YAML parsing, validation, address allocation
│   │   ├── src/topology/        # Template builders (single/linear/tree/torus)
│   │   ├── src/config.rs        # Host/switch/link/controller configuration types
│   │   ├── src/experiment.rs    # Timed scenarios, checks, metadata/artifacts
│   │   └── src/runtime/         # Namespaces, rtnetlink, hosts, switches, OVSDB,
│   │                            # controllers, tc/netem/HTB, NAT, state, exec, lab scope
│   └── nanonet-cli/             # CLI published as `nanonet-cli`, binary `nanonet`
├── docs/                        # Guides and reference documentation
├── examples/                    # YAML topology and scenario examples
├── packaging/                   # systemd service unit
├── schema/                      # JSON Schema for topology files
├── Dockerfile
└── README.md
```

## Test commands

```bash
# Format, lint and workspace tests
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# Root/user-namespace runtime integration tests
unshare -Urmn cargo test -p nanonet --test runtime -- --ignored --test-threads=1

# Smoke test deployment without root inside a user namespace
mkdir -p /tmp/nanonet/netns /tmp/nanonet/run
unshare -Urmn env \
  NANONET_NETNS_DIR=/tmp/nanonet/netns \
  NANONET_RUN_DIR=/tmp/nanonet/run \
  target/debug/nanonet up examples/topology.yaml --test pingall
```

The workspace tests include CLI smoke tests that deploy inside user namespaces
when available, optional iperf tests, and optional private OVSDB/vSwitchd smoke
tests (including OVS VLAN configuration) when the Open vSwitch tools are
installed. The ignored runtime suite measures shaping accuracy, forwarding,
static ARP/MAC, NAT, teardown cleanup, concurrent lab isolation and router
forwarding.

## Environment overrides

- `NANONET_NETNS_DIR` — base namespace directory (default `/run/netns`)
- `NANONET_RUN_DIR` — state directory (default `/run/nanonet`)
- `NANONET_OVS_DB_SOCK` — OVSDB socket path
- `NANONET_ROOTLESS` — internal marker set by `--rootless`
- `RUST_LOG` — tracing filter

Production runs should use the defaults; the overrides exist for tests and
rootless/user-namespace workflows.

## Benchmarks

```bash
mkdir -p /tmp/nanonet-bench/netns /tmp/nanonet-bench/run
unshare -Urmn env \
  NANONET_NETNS_DIR=/tmp/nanonet-bench/netns \
  NANONET_RUN_DIR=/tmp/nanonet-bench/run \
  cargo run --release -p nanonet --example bench -- 50
```

See [Benchmarks & isolation](benchmarks.md).

## CI

`.github/workflows/ci.yml` runs on pushes to `main` and on pull requests:

1. `cargo fmt --all -- --check`
2. `cargo clippy --workspace --all-targets -- -D warnings`
3. `cargo test --workspace`
4. `unshare -Urmn cargo test -p nanonet --test runtime -- --ignored --test-threads=1`
5. `cargo build --release --bin nanonet`

## Publishing a release

Publish the library before the CLI:

```bash
cargo publish -p nanonet
cargo publish -p nanonet-cli
```

Keep versions in `crates/nanonet-core/Cargo.toml` and the `nanonet` dependency
version in `crates/nanonet-cli/Cargo.toml` aligned.
