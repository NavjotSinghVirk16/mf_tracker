FROM alpine:3.21

RUN apk add --no-cache ca-certificates curl poppler-utils tzdata

ENV TZ=Asia/Kolkata
ENV DATA_DIR=/data
ENV PORT=8077

ARG GITHUB_REPO=NavjotSinghVirk16/mf_tracker
ARG VERSION=latest

WORKDIR /app

RUN if [ "$VERSION" = "latest" ]; then \
      URL="https://github.com/${GITHUB_REPO}/releases/latest/download/mf_tracker-linux-musl"; \
    else \
      URL="https://github.com/${GITHUB_REPO}/releases/download/${VERSION}/mf_tracker-linux-musl"; \
    fi && \
    curl -fL "$URL" -o /app/mf_tracker && \
    chmod +x /app/mf_tracker

VOLUME ["/data"]
EXPOSE 8077

CMD ["/app/mf_tracker"]
