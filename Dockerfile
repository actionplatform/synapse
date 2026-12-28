FROM rust:1.100.0-slim-bookworm AS manifests

WORKDIR /src

COPY Cargo.toml Cargo.lock ./
COPY shared ./shared
COPY server ./server
COPY client ./client
RUN sed -i 's/^version = ".*"/version = "0.0.0"/' Cargo.toml \
    && sed -i '/^name = "synapse-/{n;s/.*/version = "0.0.0"/}' Cargo.lock \
    && find shared server client -type f ! -name Cargo.toml ! -path shared/link/build.rs ! -path 'shared/link/proto/*' -delete \
    && find shared server client -type d -empty -delete \
    && find shared server client -name Cargo.toml -printf '%h\n' | while read -r crate; do \
        mkdir -p "$crate/src" && touch "$crate/src/lib.rs" && echo 'fn main() {}' > "$crate/src/main.rs"; \
    done

FROM rust:1.100.0-slim-bookworm AS dependencies

WORKDIR /src

COPY --from=manifests /src ./
RUN cargo build --release --locked -p synapse-cli

FROM dependencies AS build

COPY Cargo.toml Cargo.lock ./
COPY shared ./shared
COPY server ./server
COPY client ./client
RUN find shared server client -name '*.rs' -exec touch {} + \
    && cargo build --release --locked -p synapse-cli

FROM debian:bookworm-slim

RUN useradd --create-home --uid 10001 synapse \
    && install -d -o synapse -g synapse -m 700 /home/synapse/.synapse

COPY --from=build /src/target/release/synapse /usr/local/bin/synapse

ENV SYNAPSE_STATE=memory

USER synapse
EXPOSE 7878

HEALTHCHECK --interval=30s --timeout=12s --start-period=90s --retries=5 CMD ["synapse", "health"]

ENTRYPOINT ["synapse"]
CMD ["server", "--bind", "0.0.0.0:7878"]
