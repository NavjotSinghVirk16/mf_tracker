FROM alpine:3.21

WORKDIR /app

# Runtime dependencies:
# - poppler-utils: `pdftotext` for unlocking/parsing CAMS CAS PDFs
# - ca-certificates: HTTPS calls to AMFI feeds
# - tzdata: ensures `TZ=Asia/Kolkata` triggers the 11:15 PM IST nightly sync
# - sqlite: CLI tool for inspecting DBs if needed
RUN apk add --no-cache poppler-utils ca-certificates tzdata sqlite

# Copy the pre-compiled release binary from your host workspace
COPY target/x86_64-unknown-linux-musl/release/mf_tracker /usr/local/bin/mf_tracker

ENV DATA_DIR=/data \
    PORT=8080 \
    TZ=Asia/Kolkata

RUN mkdir -p /data

EXPOSE 8077

CMD ["mf_tracker"]
