FROM debian:trixie-slim

ENV DEBIAN_FRONTEND=noninteractive
ENV TZ=Asia/Kolkata
ENV DATA_DIR=/data
ENV PORT=8077
ENV LD_LIBRARY_PATH=/app

ARG GITHUB_REPO=NavjotSinghVirk16/mf_tracker
ARG VERSION=latest

WORKDIR /app

# Install runtime dependencies, fetch PDFium + mf_tracker release binary, then purge curl
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        ca-certificates \
        tzdata \
        libstdc++6 \
        curl \
    && curl -fsSL https://github.com/bblanchon/pdfium-binaries/releases/latest/download/pdfium-linux-x64.tgz \
        | tar -xz -C /app --strip-components=1 lib/libpdfium.so \
    && if [ "$VERSION" = "latest" ]; then \
        URL="https://github.com/${GITHUB_REPO}/releases/latest/download/mf_tracker-linux-gnu"; \
       else \
        URL="https://github.com/${GITHUB_REPO}/releases/download/${VERSION}/mf_tracker-linux-gnu"; \
       fi \
    && curl -fsSL "$URL" -o /app/mf_tracker \
    && chmod 755 /app/mf_tracker \
    && apt-get purge -y --auto-remove curl \
    && rm -rf /var/lib/apt/lists/*

VOLUME ["/data"]
EXPOSE 8077

CMD ["/app/mf_tracker"]
