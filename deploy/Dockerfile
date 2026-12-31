FROM rust:1.93-slim-bookworm AS build
RUN apt-get update && apt-get install -y --no-install-recommends gcc libc6-dev
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY .cargo .cargo
COPY crates crates
RUN cargo build --release --locked -p srd-server

FROM debian:bookworm-slim
RUN useradd --system --uid 10001 srd && install -d -o srd /data
COPY --from=build /src/target/release/srd-server /usr/local/bin/
USER srd
ENV SRD_DB=/data/srd.sqlite SRD_LISTEN=0.0.0.0:8080
VOLUME /data
EXPOSE 8080
CMD ["srd-server"]
