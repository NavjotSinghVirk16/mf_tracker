# --- STAGE 1: Build the Rust binary on Alpine (musl) ---
FROM rust:1-alpine AS builder

# Install C build tools needed to compile `rusqlite` (bundled SQLite) on Alpine
RUN apk add --no-cache musl-dev

WORKDIR /app

# 1. Cache dependencies first so future code edits rebuild in seconds
COPY Cargo.toml Cargo.lock ./
RUN mkdir src && echo "fn main() {}" > src/main.rs
RUN cargo build --release
RUN rm -rf src

# 2. Build your real application binary
COPY src ./src
COPY migrations ./migrations
RUN touch src/main.rs && cargo build --release

# --- STAGE 2: Ultra-lightweight Alpine runtime (~28 MB total) ---
FROM alpine:latest

# Install `poppler-utils` (provides `pdftotext`),`ca-certificates` and tzdata
RUN apk add --no-cache poppler-utils ca-certificates tzdata

WORKDIR /app

# Copy only the compiled Rust binary from Stage 1
COPY --from=builder /app/target/release/mf_tracker /usr/local/bin/mf_tracker

ENV DATA_DIR=/data
ENV PORT=8080

EXPOSE 8080

CMD ["mf_tracker"]
