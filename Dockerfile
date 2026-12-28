FROM rust:1.98-slim-bookworm AS build

WORKDIR /src

COPY Cargo.toml Cargo.lock ./
COPY shared ./shared
COPY server ./server
COPY client ./client
RUN cargo build --release --locked -p synapse-cli

FROM debian:bookworm-slim

RUN useradd --create-home --uid 10001 synapse \
    && install -d -o synapse -g synapse -m 700 /home/synapse/.synapse

COPY --from=build /src/target/release/synapse /usr/local/bin/synapse

ENV SYNAPSE_STATE=memory

USER synapse
EXPOSE 7878

ENTRYPOINT ["synapse"]
CMD ["server", "--bind", "0.0.0.0:7878"]
