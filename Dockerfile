# The SS2RS dedicated server (docs/DEDICATED_SERVER.md).
#
#   docker build -t ss2-server .
#   docker run --rm -p 25600:25600/udp -v "$HOME/ss2:/data:ro" ss2-server
#
# The image holds the server (`ss2-server` and the game it starts, without sound and gamepads) and nothing else: **no game
# data is ever copied into it**. /data is the player's own Serious Sam 2 install.

FROM rust:1.99.1-slim AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock rust-toolchain.toml ./
COPY crates ./crates
COPY xtask ./xtask
COPY tools ./tools
# The reproducible release flags of scripts/dist-flags.sh are for the release archives; an image
# build only needs the locked dependency versions.
RUN cargo build --profile dist --locked --no-default-features -p ss2-app -p ss2-server

FROM debian:bookworm-slim
RUN useradd --system --create-home --home-dir /home/ss2 --shell /usr/sbin/nologin ss2 \
    && mkdir -p /config /data
COPY --from=build /src/target/dist/ss2-app /src/target/dist/ss2-server /usr/local/bin/
USER ss2
WORKDIR /home/ss2
EXPOSE 25600/udp
VOLUME ["/data"]
ENTRYPOINT ["/usr/local/bin/ss2-server"]
CMD ["--data", "/data"]
