#!/bin/sh
# Print the device's current map view as JSON. Usage: tools/view.sh [host]
cd "$(dirname "$0")/.." || exit 1
T=$(sed -n 's/.*OTA_TOKEN "\(.*\)"/\1/p' esp-idf/main/secrets.h)
curl --fail -sS -H "X-Token: $T" "http://${1:-aisdevice.local}/view"
