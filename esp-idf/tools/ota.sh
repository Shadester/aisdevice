#!/bin/sh
# Upload build/aisdevice.bin over Wi-Fi. Usage: tools/ota.sh [host]   (default aisdevice.local)
cd "$(dirname "$0")/.." || exit 1
T=$(sed -n 's/.*OTA_TOKEN "\(.*\)"/\1/p' main/secrets.h)
curl --fail -sS -H "X-Token: $T" --data-binary @build/aisdevice.bin "http://${1:-aisdevice.local}/ota"
