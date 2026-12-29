#!/bin/sh
set -e

TARGET_STATIC="${STATIC_DIR:-/app/static}"
MARKER_FILE="$TARGET_STATIC/.default_static.sha256"
mkdir -p "$TARGET_STATIC"

CURRENT_HASH=$(cd /app/default_static && find . -type f | sort | xargs sha256sum | sha256sum | awk '{print $1}')
PREV_HASH=""
[ -f "$MARKER_FILE" ] && PREV_HASH=$(cat "$MARKER_FILE")

if [ ! -f "$TARGET_STATIC/index.html" ]; then
    echo "Initializing static UI files in $TARGET_STATIC..."
    cp -rf /app/default_static/. "$TARGET_STATIC/"
    echo "$CURRENT_HASH" > "$MARKER_FILE"
elif [ "${OVERWRITE_STATIC:-false}" = "true" ] && [ "$CURRENT_HASH" != "$PREV_HASH" ]; then
    echo "New UI release detected; updating static UI files in $TARGET_STATIC..."
    cp -rf /app/default_static/. "$TARGET_STATIC/"
    echo "$CURRENT_HASH" > "$MARKER_FILE"
else
    echo "Static UI up to date (preserving existing files in $TARGET_STATIC)."
fi

TARGET_CONFIG="${CONFIG_DIR:-/app/config}"
if [ -d /app/default_config ] && [ -w "$TARGET_CONFIG" ]; then
    for f in /app/default_config/*.json; do
        [ -f "$f" ] || continue
        dest="$TARGET_CONFIG/$(basename "$f")"
        if [ ! -f "$dest" ]; then
            echo "Seeding default config file: $dest"
            cp "$f" "$dest"
        elif [ "${OVERWRITE_CONFIG:-false}" = "true" ]; then
            echo "OVERWRITE_CONFIG=true; updating config file: $dest"
            cp -f "$f" "$dest"
        fi
    done
fi

exec /app/mf_tracker
