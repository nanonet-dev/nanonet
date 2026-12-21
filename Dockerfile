FROM rust:1.85-bookworm AS builder
WORKDIR /src
COPY . .
RUN cargo build --release --locked --bin nanonet

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        ca-certificates iputils-ping iperf3 tcpdump \
    && rm -rf /var/lib/apt/lists/*
COPY --from=builder /src/target/release/nanonet /usr/local/bin/nanonet
ENTRYPOINT ["nanonet"]
CMD ["--help"]
