# syntax=docker/dockerfile:1
#
# Tular server image. Templates, static files, docs, the widget and the demo shop are
# embedded into the binary at compile time (askama, rust-embed, include_str!), so the
# runtime image holds only the binary. No Node and no Tailwind CLI: the built
# crates/tular-server/static/app.css is committed.

# ---- builder ---------------------------------------------------------------------------
FROM rust:1-bookworm AS builder

# aws-lc-sys (rustls) can want cmake; cheap insurance.
RUN apt-get update \
 && apt-get install -y --no-install-recommends cmake \
 && rm -rf /var/lib/apt/lists/*

WORKDIR /src

# Layer 1: dependencies only. Copy the manifests, stub every workspace member, build once.
# This layer is reused until Cargo.toml or Cargo.lock change. rust-toolchain.toml is left out
# on purpose: the image already ships stable, and the file would make rustup fetch
# rustfmt/clippy for nothing.
COPY Cargo.toml Cargo.lock ./
COPY crates/tular-core/Cargo.toml crates/tular-core/Cargo.toml
COPY crates/tular-promo/Cargo.toml crates/tular-promo/Cargo.toml
COPY crates/tular-referral/Cargo.toml crates/tular-referral/Cargo.toml
COPY crates/tular-server/Cargo.toml crates/tular-server/Cargo.toml
RUN mkdir -p crates/tular-core/src crates/tular-promo/src crates/tular-referral/src crates/tular-server/src \
 && for c in tular-core tular-promo tular-referral tular-server; do : > "crates/$c/src/lib.rs"; done \
 && echo 'fn main() {}' > crates/tular-server/src/main.rs \
 && cargo build --release --locked -p tular-server

# Layer 2: the real sources. include_str! reaches outside the crate (../../../../docs,
# widget, examples), so those folders must be in the build context and copied here.
COPY crates ./crates
COPY docs ./docs
COPY widget ./widget
COPY examples ./examples
# The stubs above can be newer than the real files' mtimes; touch so cargo rebuilds our crates.
RUN find crates -type f -name '*.rs' -exec touch {} + \
 && cargo build --release --locked -p tular-server \
 && install -D -m 0755 target/release/tular /out/usr/local/bin/tular

# Data dir owned by the distroless nonroot user (uid 65532). A named volume copies this
# ownership the first time it is mounted, so SQLite can write without any chown step.
RUN mkdir -p /out/data && chown -R 65532:65532 /out/data

# ---- runtime ---------------------------------------------------------------------------
FROM gcr.io/distroless/cc-debian12:nonroot

COPY --from=builder /out/usr/local/bin/tular /usr/local/bin/tular
COPY --from=builder --chown=65532:65532 /out/data /data

WORKDIR /data
VOLUME /data

ENV TULAR_DATABASE=/data/tular.db \
    TULAR_BIND=0.0.0.0:8080

EXPOSE 8080

HEALTHCHECK --interval=30s --timeout=5s --start-period=15s --retries=3 \
  CMD ["/usr/local/bin/tular","healthcheck"]

ENTRYPOINT ["/usr/local/bin/tular"]
CMD ["serve"]
