# AIS ship tracker

A pocket-sized live ship map for the **Waveshare ESP32-S3-Touch-LCD-3.5-C**. It shows vessels moving around San Francisco Bay on a 3.5" touch screen, on a map drawn on the device from OpenStreetMap coastline data. Tap a ship to see what it is, where it is going, and scan a QR code to open its page with photos on VesselFinder.

Two firmwares for the same board, same features: [`esp-idf/`](esp-idf) (C, ESP-IDF 5.5 and LVGL 9.6) and [`rust/`](rust) (bare-metal Rust, no ESP-IDF; see [The Rust version](#the-rust-version)). No phone, PC or cloud account is needed after setup, only Wi-Fi.

Rust firmware (top) and ESP-IDF firmware (bottom). Ships are colored by type.

| Overview | Tap a ship | Zoomed in |
|:---:|:---:|:---:|
| ![Bay overview, Rust](docs/rust/landscape-map.png) | ![Ship card with QR code, Rust](docs/rust/landscape-card.png) | ![Zoomed to the San Francisco waterfront, Rust](docs/rust/landscape-zoom.png) |
| ![Bay overview, ESP-IDF](docs/esp-idf/landscape-map.png) | ![Ship card with QR code, ESP-IDF](docs/esp-idf/landscape-card.png) | ![Zoomed to the San Francisco waterfront, ESP-IDF](docs/esp-idf/landscape-zoom.png) |

Show only the ships you care about, here cargo ships. The filter page, the map and the ship list all follow it, and it works in portrait as well as landscape (Rust, portrait; the ESP-IDF screenshots are in the gallery):

| Filter | Map | List |
|:---:|:---:|:---:|
| ![Filter page with only cargo ships switched on](docs/rust/portrait-filter-cargo.png) | ![Map with only cargo ships](docs/rust/portrait-map-cargo.png) | ![Ship list with the cargo ships](docs/rust/portrait-list-cargo.png) |

*Screenshots are taken from the running devices with `tools/screenshot.sh`. [More screenshots, both firmwares](docs/screenshots.md).*

## Features

- **Live map.** About 250 ships in the Bay at a time. Moving ships are triangles pointing along their course, ships at rest are squares.
- **Real coastline.** Land is filled from OpenStreetMap polygons, rendered on the device and cached, so panning is smooth.
- **Touch controls.** Drag to pan, pinch or use `+` / `-` to zoom (8x range), tap a ship to select it.
- **Colored by type.** Cargo, tankers, passenger, high-speed craft, sailing and pleasure, fishing, military, tugs and other each have their own marker color, picked to stay apart for common colour blindness; the filter page shows the key.
- **Ship card.** Name, type, flag, size, draft, route (`LAX -> OAK`), ETA, navigation status, speed, course, heading and a QR code to the ship's VesselFinder page.
- **Ship list.** All ships, moving ones first, tap a row to jump to that ship on the map.
- **Ship filter.** A settings page (gear button) switches categories on and off: cargo, tankers, passenger, high-speed craft, sailing and pleasure craft, fishing, military and law enforcement, tugs and service vessels, other. Each row shows how many ships of that kind are around, and there is a "moving ships only" switch. The choice is saved and survives reboots; the status label reads "x of y ships" while anything is hidden.
- **Auto-rotation.** The accelerometer switches between portrait and landscape in all four directions.
- **Over-the-air updates and screenshots** over Wi-Fi, so after the first flash you never need the USB cable.
- **Any area.** `python3 tools/region.py "<place>"` retargets it to other waters. See [Show another area](#show-another-area).

## Hardware

- [Waveshare ESP32-S3-Touch-LCD-3.5-C](https://www.waveshare.com/wiki/ESP32-S3-Touch-LCD-3.5) (ESP32-S3, 16 MB flash, 8 MB PSRAM, ST7796 320x480 display, FT6336 touch, QMI8658 IMU). The "-C" camera variant is the one used here. The "3.5B" is a different panel and will not work without driver changes.
- A USB-C cable. The board runs from USB power; no battery is needed.

## Quick start

Pick a firmware: both do the same on the same board, and you can switch between them (same partition layout) any time. Each has its own README with the full steps. Either one needs Wi-Fi with internet access, and a `secrets.h` with your Wi-Fi name, password and an OTA token (shared by both):

```sh
git clone https://github.com/Shadester/aisdevice.git
cd aisdevice
cp esp-idf/main/secrets.example.h esp-idf/main/secrets.h     # then edit it
```

| | [ESP-IDF (C)](esp-idf/README.md) | [Rust](rust/README.md) |
|---|---|---|
| Needs | [ESP-IDF 5.5](https://docs.espressif.com/projects/esp-idf/en/v5.5/esp32s3/get-started/) | [`espup`](https://github.com/esp-rs/espup) and [`espflash`](https://github.com/esp-rs/espflash), no ESP-IDF |
| First flash (USB) | `cd esp-idf`<br>`. ~/esp/esp-idf-v5.5.4/export.sh`<br>`idf.py set-target esp32s3`<br>`idf.py build`<br>`idf.py -p <port> flash` | `espup install --targets esp32s3`<br>`. ~/export-esp.sh`<br>`rust/flash.sh <port>` |
| Update over Wi-Fi | `cd esp-idf`<br>`idf.py build && tools/ota.sh <ip>` | `rust/ota.sh <ip>` |
| Screenshot, map view | `tools/screenshot.sh <ip> shot.png`, `tools/view.sh <ip>` | same |
| Host tests | `esp-idf/tools/test.sh` | `cd rust/core && cargo test` |

The device joins Wi-Fi, connects to the AIS feed and the map fills with ships within about ten seconds. If the upload fails, hold **BOOT**, tap **RESET**, release **BOOT** and try again.

> **Flashing replaces whatever firmware was on the board.** To keep a way back, read the flash first:
> `esptool --port <port> --no-stub read-flash 0 0x1000000 factory.bin` (about 5 minutes; `--no-stub` is needed on this board).

After the first flash, the device serves HTTP on port 80 (also as `aisdevice.local`; pass the IP if name lookup is slow, it is in the serial log as `wifi up, ip ...`). All endpoints require the `OTA_TOKEN` in an `X-Token` header (the scripts add it). It is plain HTTP with a shared token, meant for a trusted home network, not the open internet. A new image that crashes on boot is rolled back automatically to the previous one; it is marked good after running for 15 seconds.

## The two firmwares

[`esp-idf/`](esp-idf/README.md) is the C firmware on ESP-IDF and LVGL. [`rust/`](rust/README.md) is the same firmware written in Rust on `esp-hal` 1.3 and Embassy, with no ESP-IDF and no LVGL: the map, ship card with QR code, list, filter, pinch zoom, auto-rotation, TLS-verified feed, OTA, screenshot and debug endpoints all work. The UI runs on the second core, so a slow TLS handshake or Wi-Fi hiccup never freezes the screen. Build and flash steps are in [`rust/README.md`](rust/README.md). The two share the board, the partition table, the HTTP endpoints and `secrets.h`.

Measured on the same board (San Francisco Bay, about 200 ships, 2026-12-15). The C numbers come from a temporary timing build (LVGL refresh start to ready, `esp_timer` around the map render, heap log); the Rust numbers from `GET /status`.

| | ESP-IDF + LVGL (C) | Rust |
|---|---|---|
| App image | 1,563,072 B | 1,351,136 B (14% smaller) |
| Redraw with ships (render into the display, SPI send included) | 76-88 ms (40 MHz SPI) | 56 ms (draw 24 + send 32, 80 MHz SPI with DMA) |
| Re-render the coastline after a view change | 61 ms | 37 ms |
| Pan or zoom step, coastline plus redraw | about 145 ms | about 93 ms (a drag only shifts the cached map: 56 ms) |
| Internal RAM heap free while running | about 60 KB (low point 38 KB) | about 45 KB (a fixed 170 KB heap, so not directly comparable) |
| PSRAM free (of 8 MB) | 7.23 MB | 7.50 MB |
| OTA upload of the image over Wi-Fi | 201 s | 33 s |
| Reset to Wi-Fi up | 3.1 s | 4 s |
| Reset to first ships on screen | about 10 s | about 12 s |

The Rust version is smaller, uses less PSRAM, redraws and uploads faster, and its UI never blocks on the network, because the UI has its own core. Its internal-RAM heap has less headroom than the C one, and it verifies the server certificate with unreleased `embedded-tls` (details in `CLAUDE.md`).

## Using it

| Gesture | Action |
|---|---|
| Drag | Pan the map |
| Pinch, or `+` / `-` | Zoom |
| Tap a ship | Show its card and QR code |
| Tap empty water | Close the card |
| List button | Open the ship list, tap a row to jump to the ship |
| Gear button | Open the ship filter |

Turn the board to rotate the screen. The default view resets on every rotation.

## Show another area

One command sets up everything that is specific to a place, for both firmwares: the coastline polygons and the area settings (AIS feed box, longitude squeeze, default views). It writes `esp-idf/main/{coast.c,coast.h,region.h}` and `rust/core/src/{coast.rs,region.rs}`.

```sh
python3 tools/region.py "Gothenburg, Sweden"
# then rebuild and update the firmware you use: esp-idf/ (idf.py build && tools/ota.sh <ip>) or rust/ (rust/ota.sh <ip>)
```

It looks the place up on OpenStreetMap, downloads the coastline from Overpass, builds the land polygons, checks them, and reports how many ships the AIS feed has seen in the area. Python 3 is all it needs. Try `--dry-run` first to see the boxes and the ship count without writing anything.

| Option | Meaning |
|---|---|
| `--center LAT LON` | Use coordinates instead of a place name |
| `--radius KM` | Half-size of the coastline data box (default 70) |
| `--feed-radius KM` | Half-size of the AIS feed box (default 28), must lie inside the data box |
| `--bbox S W N E`, `--feed-bbox S W N E` | Give either box explicitly |
| `--tolerance DEG` | Polygon simplification (default 0.0002, about 22 m). Raise it for coasts with many islands |
| `--source auto\|overpass\|natural-earth` | Coastline source. `auto` (default) uses OpenStreetMap via Overpass and falls back to Natural Earth if no server answers |
| `--firmware both\|esp-idf\|rust` | Which firmware's files to write (default both) |
| `--geojson FILE` | Use a coastline export you made yourself (see below) |

**Things to know**

- The area needs some coastline in it: land is drawn against sea. Inland areas are not supported.
- Bigger boxes and ragged coasts cost flash and redraw time. The Bay at 1.3 x 1.1 degrees is about 7,500 points (60 KB). The script prints the size; if it is far above that, use a smaller `--radius` or a larger `--tolerance`.
- AIS coverage comes from the [Open Waters](https://openwaters.io/api/ais/) feed. If the ship count is 0 the area probably has no receivers in range. Anonymous use also has limits, so a very large feed box may be rejected.
- **Natural Earth fallback.** If Overpass is down, `auto` uses the public-domain [Natural Earth](https://www.naturalearthdata.com/) 1:10 million coastline (one 10 MB download from GitHub, no server limits). It is coarse, accurate to roughly 1 km: the Bay and Gothenburg's coast are recognisable, but small islands and harbours are missing (Gothenburg's archipelago collapses to one polygon). You can ask for it with `--source natural-earth`.
- **If no Overpass server answers** (they are public and often busy, and they ban anonymous tools such as plain `curl`; the script identifies itself and retries), it prints the query. Run it at https://overpass-turbo.eu (settings, pick another server), choose *Export > GeoJSON > download*, then run `python3 tools/region.py --geojson export.geojson --bbox S W N E` with the same box you queried.
- The self-test samples the coastline and checks that land is on the correct side. It refuses to write the data if the polygons come out flipped or the box was wrong.
- The default views are centred on the feed box. To tune them, pan and zoom on the device, run `tools/view.sh <device-ip>`, and put the numbers into `PORTRAIT_*` / `LANDSCAPE_*` in `esp-idf/main/region.h` and `rust/core/src/region.rs` (`scale` = fit x 2^zf, see the comments there). The golden render hashes in the tests belong to the San Francisco data; for another area they are skipped.

## How it works

```
Open Waters AIS ──websocket + REST──▶ feed ──ship table (PSRAM)──▶ map ──▶ display (ST7796)
   (JSON)                              Wi-Fi, parsing               cached coastline + ships
                                                                      ▲
FT6336 touch ───────────────────────────────────────────────────────┤
QMI8658 IMU (rotation) ──────────────────────────────────────────────┘
```

- **Ships.** A websocket subscribed to the area box delivers positions and static data as JSON, and a REST snapshot every 10 minutes fills in names, types and destinations that ships only broadcast every few minutes. Ships not heard from for 10 minutes drop off. Markers are colored by type, with a palette that stays apart for common colour blindness; the filter page doubles as the legend.
- **Map.** The land polygons are filled with an even-odd scanline fill into a cached canvas in PSRAM and redrawn only when the view changes. Ships are drawn on top, so they update without re-rendering the map.
- **Screen.** Rotation is done in hardware by the panel, so it costs no CPU. The ship list only draws visible rows, which keeps it instant with hundreds of ships.

| Path | Purpose |
|---|---|
| [`esp-idf/`](esp-idf/README.md) | The C firmware (ESP-IDF 5.5, LVGL 9.6) with its host tests |
| [`rust/`](rust/README.md) | The Rust firmware (`esp-hal` + Embassy): `core/` hardware-independent logic with tests, `firmware/` the device code |
| `tools/` | `region.py` (set up the map for any area, both firmwares), `mkcoast.py`, `screenshot.sh`, `view.sh` |
| `docs/` | Screenshots |
| `CLAUDE.md` | Hardware notes, pin table, measured screen and touch orientation, project notes |

## Tests

`esp-idf/tools/test.sh`: the C host tests (ship type and destination text, the map projection, the rasterizer with pixel hashes of the San Francisco map) and the area tools in `tools/`. `cd rust/core && cargo test`: the same cases and golden hashes for the Rust code. No board needed.

## Limitations

- **Not for navigation.** AIS data here is community-sourced, can be minutes old and can be wrong. Do not use it to steer a vessel.
- **Coverage depends on the feed.** Only ships in range of terrestrial AIS receivers show up, so open-sea traffic is missing. The default feed ([Open Waters](https://openwaters.io/api/ais/)) is an anonymous, free service with rate limits and no uptime guarantee. It relays other feeds, so its terms and availability can change.
- **The QR code** opens `vesselfinder.com/vessels/details/<IMO>`. Only larger ships have an IMO number. Small craft fall back to the VesselFinder map for that MMSI, with no photos.
- **Only San Francisco Bay is configured** out of the box. Other areas follow the steps above.
- Developed and tested on a single board. The "3.5B" variant has a different display and needs another driver.

## Credits

- Ship data: [Open Waters AIS](https://openwaters.io/api/ais/) (relaying other community feeds).
- Map data: © [OpenStreetMap](https://www.openstreetmap.org/copyright) contributors, [ODbL](https://opendatacommons.org/licenses/odbl/). `esp-idf/main/coast.c` and `rust/core/src/coast.rs` are derived from it (or, with the fallback, from public-domain [Natural Earth](https://www.naturalearthdata.com/) data).
- QR links: [VesselFinder](https://www.vesselfinder.com/).
- C firmware libraries: [LVGL](https://lvgl.io/), ESP-IDF and the Espressif components `esp_lvgl_port`, `esp_lcd_st7796`, `esp_lcd_touch_ft5x06`, `esp_websocket_client` and `mdns`.
- Rust firmware libraries: [`esp-hal`](https://github.com/esp-rs/esp-hal), Embassy, `mipidsi`, `embedded-tls`, `fontdue` (fonts rendered at build time) and [Montserrat](https://github.com/JulietaUla/Montserrat) (OFL). The bundled bootloader in `rust/boot/` is built from ESP-IDF (Apache-2.0).
- Pin mapping from the [Waveshare demos](https://github.com/waveshareteam/ESP32-S3-Touch-LCD-3.5).

## License

[MIT](LICENSE) for the code. The map data in `coast.c` and `coast.rs` is under the ODbL, see above.
