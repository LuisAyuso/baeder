FROM rust:1-slim-trixie AS build
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p baeder-server

FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/baeder-server /usr/local/bin/
ENV BAEDER_ADDR=0.0.0.0:8080 BAEDER_DATA=/data/baeder.csv
EXPOSE 8080
CMD ["baeder-server"]
