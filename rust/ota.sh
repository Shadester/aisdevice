#!/bin/sh
# Build the Rust firmware and upload it over Wi-Fi to the inactive OTA slot. Usage: rust/ota.sh [host]   (default aisdevice.local)
# Needs `. ~/export-esp.sh` and espflash on PATH. The device reboots; an image that does not run for 15 s is rolled back.
set -e
cd "$(dirname "$0")/firmware"
T=$(sed -n 's/.*OTA_TOKEN "\(.*\)"/\1/p' ../../esp-idf/main/secrets.h)
cargo build --release
espflash save-image --chip esp32s3 --flash-size 16mb target/xtensa-esp32s3-none-elf/release/aisfw /tmp/aisfw.bin
curl --fail -sS -H "X-Token: $T" --data-binary @/tmp/aisfw.bin "http://${1:-aisdevice.local}/ota"
