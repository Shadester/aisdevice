#!/bin/sh
# Grab the device screen as PNG. Usage: tools/screenshot.sh [host] [out.png]
cd "$(dirname "$0")/.." || exit 1
T=$(sed -n 's/.*OTA_TOKEN "\(.*\)"/\1/p' esp-idf/main/secrets.h)
OUT=${2:-screenshot.png}
curl --fail -sS -H "X-Token: $T" "http://${1:-aisdevice.local}/screenshot" -o "$OUT.bmp" &&
  sips -s format png "$OUT.bmp" --out "$OUT" >/dev/null && rm "$OUT.bmp" && echo "$OUT"
