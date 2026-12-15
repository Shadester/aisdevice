# Rust port (work in progress)

Bare-metal Rust (`esp-hal` + Embassy, no ESP-IDF) for the same board. Branch `rust-port`.

- `core/` (`aiscore`): hardware-independent logic (view, rasterizer, ship text, filter). `cd core && cargo test`. The tests reuse the golden render hashes of the C tests.
- `firmware/`: the device firmware. Needs the Xtensa toolchain: `espup install --targets esp32s3`, then `. ~/export-esp.sh`. Build with `cargo build --release`.
- `vendor/xtensa-lx-rt`: a patched copy of `xtensa-lx-rt 0.23.0`. With the Rust 1.100 `esp` toolchain, rustc emits separate `global_asm!` blocks in a different order and the `Reset` routine ran off its end (double exception, board silent). The patch puts the continuation into one block. Drop it when upstream fixes this.

## Flashing

Over Wi-Fi once a Rust image is on the device: `rust/ota.sh <device-ip>` (also `GET /screenshot`, same `X-Token` header as the C firmware). Rollback works the same way: an image must run 15 s or the bootloader goes back to the old slot. First time, or to recover, flash over USB. The partition layout is the same as the C firmware (`../partitions.csv`), so `idf.py flash` brings the C firmware back.

```
espflash save-image --chip esp32s3 --flash-size 16mb target/xtensa-esp32s3-none-elf/release/aisfw /tmp/aisfw.bin
espflash write-bin -p <port> 0x20000 /tmp/aisfw.bin     # ota_0, after the C project has flashed bootloader + partitions once
espflash reset -p <port>
```

Logs: `cat <port>` (do not use `espflash monitor`: reconnecting resets the chip).

## Status

Done: `aiscore` (view, rasterizer, ship text, filter, ship table, feed parsing), board bring-up, map on screen with pan and zoom, Wi-Fi (reconnect with backoff), TLS 1.3, REST snapshot and websocket feed: live ships on the map.

Known gaps against the C firmware:

- **TLS:** the server certificate chain and name are verified against ISRG Root X2 (`firmware/certs/isrg-root-x2.der`), using unreleased `embedded-tls` main pinned to a git rev (see CLAUDE.md: switch to crates.io once released). Handshake incl. verification ~1.7-2.1 s on the device. Certificate dates are not checked yet (no clock; NTP would add one).
- Layout (`firmware/src`): `main.rs` wiring; `board.rs` pins, panel, touch, IMU; `ui_task.rs` the UI core's loop; `ui/` pages (`map`, `card`, `list`, `filter`, `canvas`); `text.rs` fonts; `net.rs` Wi-Fi and mDNS; `feed.rs` + `tls.rs` + `ws.rs` the Open Waters feed; `http.rs`, `ota.rs` the web server; `flash.rs` flash writes and saved filter; `shared.rs` cross-core state; `status.rs` counters for `GET /status`.
- Two cores: core 0 runs esp-rtos with Wi-Fi, the feed, HTTP and mDNS; core 1 runs the UI as a plain loop (esp-hal `CpuControl`), so a ~2 s TLS handshake no longer freezes the screen. Flash writes (OTA, filter, rollback mark) happen on core 0 while the UI core parks itself in RAM (`flash::with_ui_parked`). Core 0 never waits on a lock core 1 releases (`shared::lock`).
- **esp-hal 1.2 bug (#6973):** on the S3 the reclaimed-RAM heap overlaps the ROM stack by 8 KB, and starting core 1 overwrites 64 bytes there. It corrupted a Wi-Fi timer (the Wi-Fi task jumped to address 0, ~1 boot in 3). Worked around by shrinking that heap by 8 KB; fixed in esp-hal 1.3.
- mDNS: answers `aisdevice.local` (A record), so `rust/ota.sh` and curl work without the IP.
- TLS, TCP and HTTP buffers live in PSRAM (`mem.rs`): in internal RAM, two TLS sessions starved the Wi-Fi driver and nothing connected (0 ships). With the websocket open about 61 KB of internal RAM stays free.
- UI done and checked on the device: map, status line, ship card with QR code, ship list, filter page (saved across reboots in the unused `phy_init` partition), pinch zoom, auto-rotation (all four holds, touch included), debug endpoints (`/view`, `/select`, `/page`, `/filter`).
- Wi-Fi: an OTA reboot first leaves the access point cleanly (`net::LEAVE`); without it the AP often refused the next join for minutes.
- The "+" and "-" glyphs are small (built-in 10x20 font).
- esp-println output is lost when nothing reads the USB port early; read logs with `cat <port>` after a reset.
