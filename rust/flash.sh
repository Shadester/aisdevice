#!/bin/sh
# Build the Rust firmware and write everything it needs over USB: the ESP-IDF bootloader (with OTA rollback) and the partition table
# from boot/ (built once from ../esp-idf, so no ESP-IDF install is needed), then the app into ota_0. Works on a blank or C-firmware board.
# Usage: rust/flash.sh [port]    Needs `. ~/export-esp.sh` (Xtensa toolchain) and espflash on PATH.
set -e
cd "$(dirname "$0")/firmware"
PORT=${1:-$(ls /dev/cu.usbmodem* | head -1)}
cargo build --release
espflash save-image --chip esp32s3 --flash-size 16mb target/xtensa-esp32s3-none-elf/release/aisfw /tmp/aisfw.bin
# espflash sometimes hangs while connecting to a busy chip: retry with a timeout
for i in 1 2 3; do timeout 60 espflash write-bin -p "$PORT" 0x0 ../boot/bootloader.bin && break; done
timeout 60 espflash write-bin -p "$PORT" 0x8000 ../boot/partition-table.bin
timeout 120 espflash write-bin -p "$PORT" 0x20000 /tmp/aisfw.bin
# after an OTA the boot-slot record may point at ota_1: erase it so the bootloader picks ota_0 again
espflash erase-region -p "$PORT" 0xf000 0x2000
espflash reset -p "$PORT"
