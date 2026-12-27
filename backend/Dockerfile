FROM rust:1-slim-bookworm@sha256:47145dcd375f5f2a29b245a79009b5a341c6001cf42e9bff5f5e5ab9f4abf16a AS build
WORKDIR /src/backend
COPY rust-toolchain.toml ./
# The pinned bootstrap image ships rustup. Use the workspace toolchain.
ARG RUSTUP_DIST_SERVER=https://static.rust-lang.org
ENV RUSTUP_TOOLCHAIN=1.101.0
RUN --mount=type=cache,target=/usr/local/rustup/downloads \
    rustup toolchain install "$RUSTUP_TOOLCHAIN" --profile minimal --no-self-update && rustc --version
COPY Cargo.toml Cargo.lock ./
COPY migrations ./migrations
COPY crates ./crates
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/backend/target \
    cargo build --locked --release --bin reviewhub && cp target/release/reviewhub /reviewhub

FROM debian:bookworm-slim@sha256:8fc23199a66929a35c183c2592c022cd5a99f07fd512fc0e1b9cee4b7329fe2c
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/
COPY --from=build /reviewhub /usr/local/bin/reviewhub
USER 10001:10001
EXPOSE 8080
ENTRYPOINT ["reviewhub"]
CMD ["api"]
