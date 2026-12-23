FROM debian:trixie-slim

ENV DEBIAN_FRONTEND=noninteractive
ENV TZ=Asia/Kolkata
ENV DATA_DIR=/data
ENV STATIC_DIR=/app/static
ENV OVERWRITE_STATIC=true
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
    && /opt/casparser/bin/pip install --no-cache-dir --upgrade pip \
    && /opt/casparser/bin/pip install --no-cache-dir casparser \
    && rm -rf /var/lib/apt/lists/*

COPY --chmod=755 entrypoint.sh /app/entrypoint.sh

# Layer 2: Downloads binary + static.tar.gz into /app/default_static (~2s on version bump)
ARG GITHUB_REPO=NavjotSinghVirk16/mf_tracker
ARG VERSION=latest

RUN mkdir -p /app/default_static \
    && python3 -c 'import os, json, tarfile, urllib.request; \
repo = os.environ["GITHUB_REPO"]; ver = os.environ["VERSION"]; \
api = "https:" + chr(47)*2 + "api.github." + "com" + chr(47) + "repos" + chr(47) + repo + "/releases?per_page=5"; \
rel = next(r for r in json.load(urllib.request.urlopen(api)) if not r["draft"]) if ver == "latest" else None; \
bin_url = next(a["browser_download_url"] for a in rel["assets"] if a["name"] == "mf_tracker-linux-gnu") if rel else ("https:" + chr(47)*2 + "github." + "com/" + repo + "/releases/download/" + ver + "/mf_tracker-linux-gnu"); \
st_url = next(a["browser_download_url"] for a in rel["assets"] if a["name"] == "static.tar.gz") if rel else ("https:" + chr(47)*2 + "github." + "com/" + repo + "/releases/download/" + ver + "/static.tar.gz"); \
print("Downloading binary:", bin_url); urllib.request.urlretrieve(bin_url, "/app/mf_tracker"); \
print("Downloading static:", st_url); urllib.request.urlretrieve(st_url, "/tmp/static.tar.gz"); \
tarfile.open("/tmp/static.tar.gz").extractall("/app/default_static"); \
os.remove("/tmp/static.tar.gz")' \
    && chmod 755 /app/mf_tracker

VOLUME ["/data", "/app/static"]
EXPOSE 8077

ENTRYPOINT ["/app/entrypoint.sh"]
