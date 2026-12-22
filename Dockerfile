FROM debian:trixie-slim

ENV DEBIAN_FRONTEND=noninteractive
ENV TZ=Asia/Kolkata
ENV DATA_DIR=/data
ENV PORT=8077
ENV CASPARSER_BIN=/opt/casparser/bin/casparser

ARG GITHUB_REPO=NavjotSinghVirk16/mf_tracker
ARG VERSION=latest

WORKDIR /app

# Install runtime dependencies, Python venv + casparser, fetch mf_tracker release/pre-release binary, then purge build/download tools
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        ca-certificates \
        tzdata \
        libstdc++6 \
        python3 \
        python3-venv \
        curl \
        jq \
    && python3 -m venv /opt/casparser \
    && /opt/casparser/bin/pip install --no-cache-dir --upgrade pip \
    && /opt/casparser/bin/pip install --no-cache-dir casparser \
    && if [ "$VERSION" = "latest" ]; then \
        URL=$(curl -fsSL "https://api.github.com/repos/${GITHUB_REPO}/releases?per_page=5" \
            | jq -r '[.[] | select(.draft == false)][0].assets[] | select(.name == "mf_tracker-linux-gnu") | .browser_download_url'); \
       else \
        URL="https://github.com/${GITHUB_REPO}/releases/download/${VERSION}/mf_tracker-linux-gnu"; \
       fi \
    && echo "Downloading binary from: $URL" \
    && test -n "$URL" \
    && curl -fsSL "$URL" -o /app/mf_tracker \
    && chmod 755 /app/mf_tracker \
    && apt-get purge -y --auto-remove curl jq \
    && rm -rf /var/lib/apt/lists/*

VOLUME ["/data"]
EXPOSE 8077

CMD ["/app/mf_tracker"]
