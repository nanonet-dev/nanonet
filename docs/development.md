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
│   └── rust/                    # Programs that use the Rust library (not published)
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

The CPU limit test is skipped unless `NANONET_CGROUP_DIR` is set. To run it, use
the delegated-cgroup command from [CPU limits](operations.md#cpu-limits) with
`unshare -Urmn cargo test -p nanonet --test runtime -- --ignored host_cpu`.

## Environment overrides

- `NANONET_NETNS_DIR` — base namespace directory (default `/run/netns`)
- `NANONET_RUN_DIR` — state directory (default `/run/nanonet`)
- `NANONET_CGROUP_DIR` — existing cgroup v2 directory for host CPU limits
  (default `/sys/fs/cgroup/nanonet`, created on demand)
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

`.github/workflows/ci.yml` runs on pushes to `main` and on pull requests. It uses
x86-64 and the static musl target that releases ship:

1. `cargo fmt --all -- --check`
2. `cargo clippy --workspace --all-targets -- -D warnings`
3. `cargo test --workspace`
4. the ignored runtime suite inside `unshare -Urmn`
5. the CPU limit test as root with its own cgroup

ARM64 is only built when releasing, on an ARM64 machine that also runs the
binary's `--version`.

Tests skip themselves when a tool such as `iperf` or Open vSwitch is missing. CI
installs the tools and sets `NANONET_TEST_NO_SKIP=1`, which makes those tests
fail instead. Set it locally to be sure that everything ran.

## Publishing a release

Releases are automated by `.github/workflows/release.yml` when a `vX.Y.Z` tag is
pushed. The workflow verifies that the workspace version, the `nanonet`
dependency version and `Cargo.lock` all match the tag, runs all CI checks,
builds static (musl) Linux release tarballs for x86-64 and ARM64, publishes
`nanonet` then `nanonet-cli` to crates.io, retries CLI publish while the
crates.io index updates, and creates a GitHub Release with the tarballs and
`SHA256SUMS`.

Tarballs are named `nanonet-vX.Y.Z-linux-arm64.tar.gz` and
`nanonet-vX.Y.Z-linux-x86_64.tar.gz`. Releases up to 0.1.5 used Rust target
names instead, so `nanonet upgrade` in those versions cannot find newer
releases; rerun the install script once to update them.

### Prepare a release

Releases are made with
[`cargo-release`](https://github.com/crate-ci/cargo-release), configured in
`release.toml`. Install it once:

```bash
cargo install cargo-release --locked
```

Then, from an up-to-date `main` with no uncommitted changes and passing CI:

```bash
cargo release patch            # dry run: shows what would happen
cargo release patch --execute  # e.g. 0.1.5 -> 0.1.6
```

Use `minor`, `major` or an exact version instead of `patch` as needed. The
command updates both versions in the root `Cargo.toml` (the crates inherit them)
and `Cargo.lock`, commits, tags `vX.Y.Z`, and pushes the commit and the tag. The
tag starts the release workflow.

If the workflow's checks fail, nothing has been published: fix the problem on
`main` and release the next version.

### crates.io authentication

The workflow supports two authentication methods automatically:

- **GitHub secret (works for first publishes):** create a crates.io API token at
  <https://crates.io/settings/tokens> and add it to the repository as the secret
  `CARGO_REGISTRY_TOKEN` (Settings → Secrets and variables → Actions).
- **Trusted publishing (no long-lived token):** once each crate exists on
  crates.io, configure a Trusted Publisher for it in the crate's crates.io
  settings with GitHub repository `nanonet-dev/nanonet`, workflow
  `release.yml`, environment left empty. Remove the `CARGO_REGISTRY_TOKEN`
  secret; the workflow then uses `rust-lang/crates-io-auth-action` via GitHub
  OIDC (`id-token: write`). A brand-new crate still needs one token-based
  publish before trusted publishing can be configured.

### Manual publish

If you need to publish manually outside CI, publish the library before the CLI:

```bash
cargo publish -p nanonet
cargo publish -p nanonet-cli
```

Keep the two versions in the root `Cargo.toml` equal.
