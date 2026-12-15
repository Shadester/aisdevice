# Rust firmware

Bare-metal Rust (`esp-hal` 1.3 + Embassy, no ESP-IDF and no LVGL) for the same board and the same features as the [C firmware](../esp-idf/README.md). The [top-level README](../README.md) has the overview and a measured comparison.

## Build and flash

Requirements: Wi-Fi with internet access, [`espup`](https://github.com/esp-rs/espup) (the Xtensa Rust toolchain) and [`espflash`](https://github.com/esp-rs/espflash). No ESP-IDF install is needed.

```sh
git clone https://github.com/Shadester/aisdevice.git
cd aisdevice
cp esp-idf/main/secrets.example.h esp-idf/main/secrets.h   # then edit: Wi-Fi name, password, OTA token (shared with the C firmware)
espup install --targets esp32s3                              # once
cargo install espflash                                       # once
. ~/export-esp.sh
rust/flash.sh /dev/cu.usbmodemXXXX                           # builds and flashes over USB, first time and recovery
```

The device joins Wi-Fi, verifies the Open Waters certificate and the map fills with ships within about ten seconds. `flash.sh` writes the ESP-IDF bootloader and partition table from `boot/` (prebuilt from `../esp-idf`, Apache-2.0, they provide the 15 s OTA rollback) and the app into `ota_0`. The partition layout is the same as the C firmware's (`../esp-idf/partitions.csv`), so `idf.py flash` brings the C firmware back.

If the upload fails, hold **BOOT**, tap **RESET**, release **BOOT** and try again.

> **Flashing replaces whatever firmware was on the board.** To keep a way back, read the flash first:
> `esptool --port <port> --no-stub read-flash 0 0x1000000 factory.bin` (about 5 minutes; `--no-stub` is needed on this board).

## Updating over Wi-Fi

After the first flash the device serves HTTP on port 80 (also as `aisdevice.local`, which answers right away here).

```sh
rust/ota.sh <device-ip>                      # builds, uploads and reboots (about 30 s)
tools/screenshot.sh <device-ip> shot.png     # PNG of the current screen
tools/view.sh <device-ip>                    # current map view as JSON
curl -H "X-Token: <OTA_TOKEN>" http://<device-ip>/status   # health: uptime, ships, memory, timings
```

All endpoints need the `OTA_TOKEN` from `secrets.h` in an `X-Token` header (the scripts add it); plain HTTP on a trusted network. A new image that does not run for 15 s is rolled back by the bootloader. Debug endpoints are the same as the C firmware's (`/view`, `/select`, `/page`, `/filter`, `/rotate?rot=0|1|2|3|auto` to hold a rotation for screenshots) plus `/status`.

Logs: `cat <port>` (do not use `espflash monitor`: reconnecting resets the chip).

## Another area

`python3 tools/region.py "<place>"` writes `core/src/coast.rs` and `region.rs` (and the C firmware's files). Then rebuild. See [Show another area](../README.md#show-another-area).

## Source layout

- `core/` (`aiscore`, `no_std`): hardware-independent logic: view, rasterizer, ship text and categories (with marker colours), filter, ship table, feed parsing, anti-aliased drawing. `cd core && cargo test` (the tests reuse the golden render hashes of the C tests, for the San Francisco data).
- `firmware/src`: `main.rs` wiring; `board.rs` pins, panel, touch, IMU; `dmaspi.rs` the display interface (80 MHz SPI, two DMA buffers); `ui_task.rs` the UI core's loop; `ui/` pages (`map`, `card`, `list`, `filter`, `canvas`); `text.rs` fonts (Montserrat, pre-rendered by `build.rs`); `net.rs` Wi-Fi and mDNS; `feed.rs` + `tls.rs` + `ws.rs` the Open Waters feed; `http.rs`, `ota.rs` the web server; `flash.rs` flash writes and the saved filter; `shared.rs` cross-core state; `status.rs` counters for `GET /status`.
- `boot/`: prebuilt bootloader and partition table, `flash.sh`, `ota.sh`.

## Design notes

Feature complete against the C firmware. Speed on the device (`GET /status`): a redraw takes about 56 ms (draw 24 ms, send 32 ms: 80 MHz SPI with double-buffered DMA, so sending overlaps conversion), the coastline re-renders in 37 ms, the first ships show about 12 s after reset (the websocket and the REST snapshot start in parallel), and an OTA upload takes 33 s. The full comparison with the C firmware is in the top-level README.

Where it differs from the C firmware:

- **TLS:** the server certificate chain and name are verified against ISRG Root X2 (`firmware/certs/isrg-root-x2.der`), using unreleased `embedded-tls` main pinned to a git rev (see CLAUDE.md: switch to crates.io once released). Handshake incl. verification ~1.7-2.1 s on the device. Certificate dates are not checked yet (no clock; NTP would add one).
- Two cores: core 0 runs esp-rtos with Wi-Fi, the feed, HTTP and mDNS; core 1 runs the UI as a plain loop (esp-hal `CpuControl`), so a ~2 s TLS handshake no longer freezes the screen. Flash writes (OTA, filter, rollback mark) go through esp-hal's flash driver, which parks the other core in RAM while it writes. Core 0 never waits on a lock core 1 releases (`shared::lock`).
- Boot crash history: esp-hal 1.2 had a bug (#6973) where the reclaimed-RAM heap overlapped the ROM stack and starting core 1 corrupted a Wi-Fi timer (~1 boot in 3). Fixed in esp-hal 1.3, which this firmware uses; 10 of 10 test boots clean.
- mDNS: answers `aisdevice.local` (A record), so `rust/ota.sh` and curl work without the IP.
- TLS, TCP and HTTP buffers live in PSRAM (`mem.rs`): in internal RAM, two TLS sessions starved the Wi-Fi driver and nothing connected (0 ships). With the websocket open about 61 KB of internal RAM stays free.
- UI done and checked on the device: map, status line, ship card with QR code, ship list, filter page (saved across reboots in the unused `phy_init` partition), pinch zoom, auto-rotation (all four holds, touch included), debug endpoints (`/view`, `/select`, `/page`, `/filter`).
- Wi-Fi: an OTA reboot first leaves the access point cleanly (`net::LEAVE`); without it the AP often refused the next join for minutes.
- esp-println output is lost when nothing reads the USB port early; read logs with `cat <port>` after a reset.
