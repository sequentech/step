# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
#
# viz-ocr: reads the printed middle name on Philippine passports (port 5080).
# Build context: packages/viz-ocr-service. Multi-arch (amd64, arm64).
# The build may use the network (crates, ONNX Runtime static library); the
# image runs fully offline: the PP-OCRv4 models are baked in (sha256-checked)
# and ONNX Runtime is linked statically. Runs as UID 10001 on a read-only root
# filesystem; it writes nothing (not even /tmp).

FROM rust:1.96.0-slim-bookworm@sha256:4732ca96fd086cb9be682050c3f0176288eebaac2b80aa2bcefccfaf198e1950 AS builder
RUN apt-get update \
 && apt-get install -y --no-install-recommends g++ ca-certificates pkg-config libssl-dev \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
# Dependency layer: build against a stub so source edits keep the cache.
RUN mkdir src && echo 'fn main() {}' > src/main.rs && touch src/lib.rs \
 && cargo build --locked --release --bin viz-ocr \
 && rm -rf src
COPY src ./src
RUN touch src/main.rs src/lib.rs && cargo build --locked --release --bin viz-ocr \
 && cp target/release/viz-ocr /viz-ocr
COPY models ./models
COPY scripts/models.sha256 ./scripts/models.sha256
RUN cd models && sha256sum -c ../scripts/models.sha256

FROM gcr.io/distroless/cc-debian12:nonroot@sha256:9dac0a79194e45a7da0158a9c6da57b217585af0786db3845d1f0ec1a0dd182f
COPY --from=builder /viz-ocr /usr/local/bin/viz-ocr
COPY --from=builder /src/models /opt/viz-ocr/models
ENV VIZ_OCR_MODELS=/opt/viz-ocr/models \
    VIZ_OCR_LISTEN=0.0.0.0:5080 \
    VIZ_OCR_WORKERS=1 \
    VIZ_OCR_THREADS=2 \
    RUST_LOG=info
USER 10001
EXPOSE 5080
HEALTHCHECK --interval=15s --timeout=3s --start-period=20s --retries=3 \
  CMD ["/usr/local/bin/viz-ocr", "--healthcheck"]
ENTRYPOINT ["/usr/local/bin/viz-ocr"]
