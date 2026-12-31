FROM debian:trixie-slim

ENV DEBIAN_FRONTEND=noninteractive
ENV TZ=Asia/Kolkata
ENV DATA_DIR=/data
ENV STATIC_DIR=/app/static
ENV OVERWRITE_STATIC=true
ENV OVERWRITE_CONFIG=false
ENV PORT=8077
ENV CASPARSER_BIN=/opt/casparser/bin/casparser

WORKDIR /app

# Layer 1: Cached OS packages & Python casparser venv (runs ONCE, zero curl/jq)
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        ca-certificates \
        tzdata \
        libstdc++6 \
        python3 \
        python3-venv \
    && python3 -m venv /opt/casparser \
    && /opt/casparser/bin/pip install --no-cache-dir casparser pypdfium2 pillow \
    && /opt/casparser/bin/pip uninstall -y pip setuptools wheel 2>/dev/null || true \
    && find /opt/casparser -type d -name "__pycache__" -exec rm -rf {} + \
    && find /opt/casparser -type f \( -name "*.pyc" -o -name "*.pyo" \) -delete \
    && rm -rf /var/lib/apt/lists/*

# Layer 2 (Optional): Cached independently so toggling INSTALL_CHROMIUM never rebuilds Layer 1 (casparser)
ARG INSTALL_CHROMIUM=false
RUN if [ "$INSTALL_CHROMIUM" = "true" ]; then \
        apt-get update && apt-get install -y --no-install-recommends chromium-headless-shell \
        && rm -rf /var/lib/apt/lists/*; \
    fi

COPY --chmod=755 entrypoint.sh /app/entrypoint.sh
# Layer 2: Downloads binary + static.tar.gz into /app/default_static (~2s on version bump)
ARG GITHUB_REPO=NavjotSinghVirk16/mf_tracker
ARG VERSION=latest
ARG ECHARTS_VERSION=latest
ARG TAILWIND_VERSION=latest

RUN mkdir -p /app/default_static/vendor /app/default_config \
    && python3 -c 'import os, json, tarfile, urllib.request; \
repo = os.environ["GITHUB_REPO"]; ver = os.environ["VERSION"]; \
api = "https:" + chr(47)*2 + "api.github." + "com" + chr(47) + "repos" + chr(47) + repo + "/releases?per_page=5"; \
rel = next(r for r in json.load(urllib.request.urlopen(api)) if not r["draft"]) if ver == "latest" else None; \
base = "https:" + chr(47)*2 + "github." + "com/" + repo + "/releases/download/" + ver; \
url_for = lambda n: next((a["browser_download_url"] for a in rel["assets"] if a["name"] == n), base + "/" + n) if rel else (base + "/" + n); \
urllib.request.urlretrieve(url_for("mf_tracker-linux-gnu"), "/app/mf_tracker"); \
urllib.request.urlretrieve(url_for("static.tar.gz"), "/tmp/static.tar.gz"); \
tarfile.open("/tmp/static.tar.gz").extractall("/app/default_static"); os.remove("/tmp/static.tar.gz"); \
urllib.request.urlretrieve(url_for("config.tar.gz"), "/tmp/config.tar.gz"); \
tarfile.open("/tmp/config.tar.gz").extractall("/app/default_config"); os.remove("/tmp/config.tar.gz"); \
ec_v = os.environ["ECHARTS_VERSION"]; tw_v = os.environ["TAILWIND_VERSION"]; \
ec_url = "https:" + chr(47)*2 + "cdn.jsdelivr." + "net/npm/echarts@" + ec_v + "/dist/echarts.min.js"; \
tw_url = "https:" + chr(47)*2 + "cdn.tailwindcss." + "com" + ("" if tw_v == "latest" else "/" + tw_v); \
fetch = lambda u, d: open(d, "wb").write(urllib.request.urlopen(urllib.request.Request(u, headers={"User-Agent": "Mozilla/5.0"})).read()); \
fetch(ec_url, "/app/default_static/vendor/echarts.min.js"); \
fetch(tw_url, "/app/default_static/vendor/tailwindcss.js")' \
    && chmod 755 /app/mf_tracker

VOLUME ["/data", "/app/static", "/app/config"]
EXPOSE 8077

ENTRYPOINT ["/app/entrypoint.sh"]
