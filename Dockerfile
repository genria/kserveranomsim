FROM ubuntu:26.04

ENV DEBIAN_FRONTEND=noninteractive
ENV RUSTUP_HOME=/usr/local/rustup
ENV CARGO_HOME=/usr/local/cargo
ENV PATH=/usr/local/cargo/bin:$PATH

RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates \
    curl \
    build-essential \
    pkg-config \
    && rm -rf /var/lib/apt/lists/*

RUN curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- \
    -y --profile minimal --default-toolchain 1.100.1 --component rustfmt,clippy \
    && rustc --version && cargo --version

WORKDIR /app

COPY rust-toolchain.toml Cargo.toml Cargo.lock ./
# Pre-cache dependencies from pinned Cargo.lock
RUN mkdir -p src tests \
    && echo 'fn main() {}' > src/main.rs \
    && echo '' > src/lib.rs \
    && cargo fetch --locked \
    && rm -rf src tests

COPY src ./src
COPY tests ./tests

RUN cargo build --release --locked

CMD ["cargo", "run", "--release", "--", "--help"]
