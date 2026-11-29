# SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only

FROM rust:1.96.0-slim-bookworm as builder

WORKDIR /app

RUN apt-get update && apt-get install -y --no-install-recommends \
    chromium \
    protobuf-compiler \
    libprotobuf-dev \
    m4 \
    make \
    pkg-config \
    libssl-dev \
    && rm -rf /var/lib/apt/lists/*

COPY ./braid ./braid
COPY ./b4 ./b4
COPY ./electoral-log ./electoral-log
COPY ./trellis ./trellis
COPY ./harvest ./harvest
COPY ./strand ./strand
COPY ./sequent-core ./sequent-core
COPY ./velvet ./velvet
COPY ./windmill ./windmill
COPY ./pgmq-broker ./pgmq-broker
COPY ./e2e ./e2e
COPY ./step-cli ./step-cli
COPY ./orare ./orare
COPY ./wrap-map-err ./wrap-map-err
COPY ./braid/scripts ./braid/scripts
COPY ./Cargo.toml ./Cargo.toml
COPY ./Cargo.lock ./Cargo.lock
COPY ./.cargo ./.cargo

WORKDIR /app/step-cli
RUN cargo build --release --locked

FROM debian:bookworm
# Install any necessary runtime dependencies for production
RUN echo "deb http://deb.debian.org/debian/ bookworm-proposed-updates main" >> /etc/apt/sources.list \
    && apt-get update \
    && apt-get install -y --no-install-recommends libssl3 chromium ca-certificates wget software-properties-common \
    && rm -rf /var/lib/apt/lists/*
# Distrust the roots behind the compromised eMudhra intermediates
# (https://github.com/sequentech/meta/issues/14445). This is the same change
# Debian ships in ca-certificates 20250419~deb12u2, so it is a no-op on a
# fixed package; it also makes a stale cached apt layer safe. The checks fail
# the build if either root is still trusted.
RUN sed -i -E 's#^mozilla/(emSign_ECC_Root_CA_-_G3|Comodo_AAA_Services_root)\.crt$#!&#' /etc/ca-certificates.conf \
    && update-ca-certificates --fresh \
    && ! grep -qxE 'mozilla/(emSign_ECC_Root_CA_-_G3|Comodo_AAA_Services_root)\.crt' /etc/ca-certificates.conf \
    && test ! -e /etc/ssl/certs/emSign_ECC_Root_CA_-_G3.pem \
    && test ! -e /etc/ssl/certs/Comodo_AAA_Services_root.pem
# Copy the compiled binaries from the builder stage (beat + windmill:main)
COPY --from=builder /app/target/release/step-cli /usr/local/bin/step-cli
WORKDIR /usr/local/bin
CMD ["/usr/local/bin/step-cli"]
