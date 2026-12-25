# Rust examples

Small programs that use the [`nanonet`](https://crates.io/crates/nanonet)
library. See the [library guide](../../docs/library.md) for the full API.

| Example | What it shows |
|---|---|
| [`quickstart`](quickstart.rs) | Deploy two hosts and a switch, ping and run a command |
| [`link_conditions`](link_conditions.rs) | Change delay and loss, and take a link down, at runtime |
| [`router`](router.rs) | Two subnets joined by a router |
| [`http_server`](http_server.rs) | An HTTP server in one host and a client in another (needs `python3`, `curl` and `bash`) |

## Run

From the repository root, build as your user and run as root:

```bash
cargo build -p nanonet-examples
sudo target/debug/quickstart
```

Or without root, where unprivileged user namespaces are enabled:

```bash
mkdir -p /tmp/nanonet/netns /tmp/nanonet/run
unshare -Urmn env \
  NANONET_NETNS_DIR=/tmp/nanonet/netns \
  NANONET_RUN_DIR=/tmp/nanonet/run \
  target/debug/quickstart
```

## Use in your own project

```bash
cargo add nanonet
```

Then copy any example into `src/main.rs`.
