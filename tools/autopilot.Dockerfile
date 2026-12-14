# Build only from a reviewed archive. Rust 1.99.1 and Node 22 on Debian bookworm.
FROM rust:1.99.1-bookworm@sha256:e6f2cff35d0f309acf8433b4f05878ed77092602c5065cc81801177da0bb3a9c AS builder
WORKDIR /src
COPY Cargo.toml Cargo.lock rust-toolchain.toml ./
COPY crates crates
COPY fixtures fixtures
COPY assets/icon.svg assets/icon.svg
COPY tools/analyzers/apple.py tools/analyzers/apple.py
RUN cargo build --locked --release --jobs 4 -p alchemi-cli

FROM node:22-bookworm@sha256:452a97b71465cc1dfb61eddf8e5f3b6f156bab7de21f37d25d8a61eaccc24844
WORKDIR /app
COPY --from=builder /src/target/release/alchemi target/release/alchemi
COPY crates/alchemi-cli/github-snapshot.mjs crates/alchemi-cli/
COPY tools/github-org.mjs tools/github-pulls.mjs tools/forge-api.mjs tools/autopilot.mjs tools/agent-brief.mjs tools/
RUN git --version && node --version && target/release/alchemi arena run >/dev/null
USER node
ENTRYPOINT ["node","tools/autopilot.mjs"]
