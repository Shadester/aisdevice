# Rust port (work in progress)

Bare-metal Rust (`esp-hal` + Embassy, no ESP-IDF) for the same board. Branch `rust-port`.

- `core/` (`aiscore`): hardware-independent logic (view, rasterizer, ship text, filter). `cd core && cargo test`. The tests reuse the golden render hashes of the C tests.
- `firmware/`: the device firmware. Needs the Xtensa toolchain: `espup install --targets esp32s3`, then `. ~/export-esp.sh`. Build with `cargo build --release`.
- `vendor/xtensa-lx-rt`: a patched copy of `xtensa-lx-rt 0.23.0`. With the Rust 1.100 `esp` toolchain, rustc emits separate `global_asm!` blocks in a different order and the `Reset` routine ran off its end (double exception, board silent). The patch puts the continuation into one block. Drop it when upstream fixes this.

## Flashing

There is no Rust OTA yet, so flash over USB. The partition layout is the same as the C firmware (`../partitions.csv`), so `idf.py flash` brings the C firmware back.

```
espflash save-image --chip esp32s3 --flash-size 16mb target/xtensa-esp32s3-none-elf/release/aisfw /tmp/aisfw.bin
espflash write-bin -p <port> 0x20000 /tmp/aisfw.bin     # ota_0, after the C project has flashed bootloader + partitions once
espflash reset -p <port>
```

Logs: `cat <port>` (do not use `espflash monitor`: reconnecting resets the chip).

## Status

Done: `aiscore`, board bring-up (I2C, TCA9554 reset, ST7796, FT6336 touch), map on screen (45 ms render, 118 ms to compose and send, live drag, +/- zoom) with placeholder ships. Next: Wi-Fi + TLS + websocket feed, then ship card, list, filter, rotation, HTTP server and OTA.
