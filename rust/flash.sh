#!/bin/sh
# Build the Rust firmware and write it to ota_0 over USB (the C project must have flashed bootloader + partitions once).
# Usage: rust/flash.sh [port]    Needs `. ~/export-esp.sh` (Xtensa toolchain) and espflash on PATH.
set -e
cd "$(dirname "$0")/firmware"
PORT=${1:-$(ls /dev/cu.usbmodem* | head -1)}
cargo build --release
espflash save-image --chip esp32s3 --flash-size 16mb target/xtensa-esp32s3-none-elf/release/aisfw /tmp/aisfw.bin
espflash write-bin -p "$PORT" 0x20000 /tmp/aisfw.bin
espflash reset -p "$PORT"
