# AIS ship tracker

A pocket-sized live ship map for the **Waveshare ESP32-S3-Touch-LCD-3.5-C**. It shows vessels moving around San Francisco Bay on a 3.5" touch screen, on a map drawn on the device from OpenStreetMap coastline data. Tap a ship to see what it is, where it is going, and scan a QR code to open its page with photos on VesselFinder.

Two firmwares for the same board, same features: [`esp-idf/`](esp-idf) (C, ESP-IDF 5.5 and LVGL 9.6) and [`rust/`](rust) (bare-metal Rust, no ESP-IDF; see [The Rust version](#the-rust-version)). No phone, PC or cloud account is needed after setup, only Wi-Fi.

| Overview | Tap a ship | Zoomed in |
|:---:|:---:|:---:|
| ![Bay overview](docs/landscape-map.png) | ![Ship card with QR code](docs/landscape-card.png) | ![Zoomed to the San Francisco waterfront](docs/landscape-zoom.png) |

Show only the ships you care about, here cargo ships. The filter page, the map and the ship list all follow it, and it works in portrait as well as landscape:

| Filter | Map | List |
|:---:|:---:|:---:|
| ![Filter page with only cargo ships switched on](docs/portrait-filter-cargo.png) | ![Map showing 14 of 258 ships](docs/portrait-map-cargo.png) | ![Ship list with the 14 cargo ships](docs/portrait-list-cargo.png) |

*Screenshots are taken from the running device with `tools/screenshot.sh`. [More screenshots](docs/screenshots.md).*

## Features

- **Live map.** About 250 ships in the Bay at a time. Moving ships are triangles pointing along their course, ships at rest are squares.
- **Real coastline.** Land is filled from OpenStreetMap polygons, rendered on the device and cached, so panning is smooth.
- **Touch controls.** Drag to pan, pinch or use `+` / `-` to zoom (8x range), tap a ship to select it.
- **Ship card.** Name, type, flag, size, draft, route (`LAX -> OAK`), ETA, navigation status, speed, course, heading and a QR code to the ship's VesselFinder page.
- **Ship list.** All ships, moving ones first, tap a row to jump to that ship on the map.
- **Ship filter.** A settings page (gear button) switches categories on and off: cargo, tankers, passenger, high-speed craft, sailing and pleasure craft, fishing, military and law enforcement, tugs and service vessels, other. Each row shows how many ships of that kind are around, and there is a "moving ships only" switch. The choice is saved and survives reboots; the status label reads "x of y ships" while anything is hidden.
- **Auto-rotation.** The accelerometer switches between portrait and landscape in all four directions.
- **Over-the-air updates and screenshots** over Wi-Fi, so after the first flash you never need the USB cable.
- **Any area.** `python3 tools/region.py "<place>"` retargets it to other waters. See [Show another area](#show-another-area).

## Hardware

- [Waveshare ESP32-S3-Touch-LCD-3.5-C](https://www.waveshare.com/wiki/ESP32-S3-Touch-LCD-3.5) (ESP32-S3, 16 MB flash, 8 MB PSRAM, ST7796 320x480 display, FT6336 touch, QMI8658 IMU). The "-C" camera variant is the one used here. The "3.5B" is a different panel and will not work without driver changes.
- A USB-C cable. The board runs from USB power; no battery is needed.

## Quick start (ESP-IDF firmware)

Requirements: [ESP-IDF 5.5](https://docs.espressif.com/projects/esp-idf/en/v5.5/esp32s3/get-started/), Wi-Fi with internet access, and Python 3 on the machine you flash from.

```sh
git clone https://github.com/Shadester/aisdevice.git
cd aisdevice/esp-idf
cp main/secrets.example.h main/secrets.h     # then edit: Wi-Fi name, password, OTA token
. ~/esp/esp-idf-v5.5.4/export.sh              # or wherever ESP-IDF lives
idf.py set-target esp32s3
idf.py build
idf.py -p /dev/cu.usbmodemXXXX flash          # first flash is over USB
```

The device joins Wi-Fi, connects to the AIS feed and the map fills with ships within a few seconds. The first build downloads LVGL and the other components from the ESP-IDF component registry.

If the upload fails, hold **BOOT**, tap **RESET**, release **BOOT** and try again. If `export.sh` says the Python virtual environment is not found, your default `python3` is newer than the one ESP-IDF was installed for: put a matching `python3` first on `PATH`.

> **Flashing replaces whatever firmware was on the board.** To keep a way back, read the flash first:
> `esptool --port <port> --no-stub read-flash 0 0x1000000 factory.bin` (about 5 minutes; `--no-stub` is needed on this board).

### Updating over Wi-Fi

After the first flash, the device serves HTTP on port 80 (also as `aisdevice.local`, though pass the IP if name lookup is slow). Find the IP in the serial log (`wifi up, ip ...`).

```sh
idf.py build && tools/ota.sh <device-ip>     # uploads build/aisdevice.bin and reboots
tools/screenshot.sh <device-ip> shot.png     # PNG of the current screen
tools/view.sh <device-ip>                    # current map view as JSON
```

All endpoints require the `OTA_TOKEN` from `secrets.h` in an `X-Token` header (the scripts add it). It is plain HTTP with a shared token, meant for a trusted home network, not the open internet. A new image that crashes on boot is rolled back automatically to the previous one; it is marked good after running for 15 seconds.

## The Rust version

`rust/` is the same firmware written in Rust on `esp-hal` 1.3 and Embassy, with no ESP-IDF and no LVGL: the map, ship card with QR code, list, filter, pinch zoom, auto-rotation, TLS-verified feed, OTA, screenshot and debug endpoints all work. The UI runs on the second core, so a slow TLS handshake or Wi-Fi hiccup never freezes the screen. Build and flash steps are in [`rust/README.md`](rust/README.md). The two share the board, the partition table, the OTA/screenshot scripts' protocol and `esp-idf/main/secrets.h`.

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

One command sets up everything that is specific to a place: the coastline polygons and `esp-idf/main/region.h` (AIS feed box, longitude squeeze, default views).

```sh
python3 tools/region.py "Gothenburg, Sweden"
idf.py build && tools/ota.sh <device-ip>      # or flash over USB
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
| `--geojson FILE` | Use a coastline export you made yourself (see below) |

**Things to know**

- The area needs some coastline in it: land is drawn against sea. Inland areas are not supported.
- Bigger boxes and ragged coasts cost flash and redraw time. The Bay at 1.3 x 1.1 degrees is about 7,500 points (60 KB). The script prints the size; if it is far above that, use a smaller `--radius` or a larger `--tolerance`.
- AIS coverage comes from the [Open Waters](https://openwaters.io/api/ais/) feed. If the ship count is 0 the area probably has no receivers in range. Anonymous use also has limits, so a very large feed box may be rejected.
- **Natural Earth fallback.** If Overpass is down, `auto` uses the public-domain [Natural Earth](https://www.naturalearthdata.com/) 1:10 million coastline (one 10 MB download from GitHub, no server limits). It is coarse, accurate to roughly 1 km: the Bay and Gothenburg's coast are recognisable, but small islands and harbours are missing (Gothenburg's archipelago collapses to one polygon). You can ask for it with `--source natural-earth`.
- **If no Overpass server answers** (they are public and often busy, and they ban anonymous tools such as plain `curl`; the script identifies itself and retries), it prints the query. Run it at https://overpass-turbo.eu (settings, pick another server), choose *Export > GeoJSON > download*, then run `python3 tools/region.py --geojson export.geojson --bbox S W N E` with the same box you queried.
- The self-test samples the coastline and checks that land is on the correct side. It refuses to write the data if the polygons come out flipped or the box was wrong.
- The default views are centred on the feed box. To tune them, pan and zoom on the device, run `tools/view.sh <device-ip>`, and put the numbers into `PORTRAIT_*` / `LANDSCAPE_*` in `esp-idf/main/region.h` (`scale` = fit x 2^zf, see the comments there).

## How it works

```
Open Waters AIS ──websocket + REST──▶ feed.c ──ship table (PSRAM)──▶ map.c ──▶ LVGL ──▶ ST7796
   (JSON)                              Wi-Fi, parsing                 canvas + overlay   display
                                                                      ▲
FT6336 touch ──▶ touch.c (LVGL input) ───────────────────────────────┘
QMI8658 IMU  ──▶ orient.c (rotation)
```

- **Ships.** A websocket subscribed to the area box delivers positions and static data as JSON, and a REST snapshot every 10 minutes fills in names, types and destinations that ships only broadcast every few minutes. Ships not heard from for 10 minutes drop off.
- **Map.** The land polygons are filled with an even-odd scanline fill into a cached canvas in PSRAM and redrawn only when the view changes. Ships are drawn on a transparent layer above it, so they update without re-rendering the map.
- **Screen.** Rotation is done in hardware by the panel, so it costs no CPU. The ship list is one custom-drawn object that only draws visible rows, which keeps it instant with hundreds of ships.

| Path | Purpose |
|---|---|
| `esp-idf/main/main.c` | Entry point: startup order, OTA rollback guard |
| `esp-idf/main/board.c` | Display, touch controller and LVGL bring-up (pins) |
| `esp-idf/main/net.c` | Wi-Fi with backoff reconnect, starts web server and feed |
| `esp-idf/main/feed.c` | Open Waters websocket + REST snapshot, JSON parsing |
| `esp-idf/main/ships.c` | Ship table in PSRAM, lock, upsert, snapshot |
| `esp-idf/main/map.c` | Map screen: pan/zoom, ship card |
| `esp-idf/main/ui_list.c`, `ui_filter.c` | Ship list page and filter page (`ui.h` is their interface to the map) |
| `esp-idf/main/view.c`, `raster.c` | Projection and the software rasterizer for the base map (no LVGL, host-tested) |
| `esp-idf/main/shipinfo.c` | AIS type, status and destination text, filter categories (no ESP-IDF, host-tested) |
| `esp-idf/main/filter.c` | Ship category filter, saved in flash |
| `esp-idf/main/touch.c` | FT6336 as an LVGL pointer, pinch distance |
| `esp-idf/main/orient.c` | Auto-rotation from the accelerometer |
| `esp-idf/main/web.c`, `web_maint.c`, `web_debug.c` | HTTP server; OTA and screenshot; debug endpoints (view, select, page, filter) |
| `esp-idf/main/region.h` | Area settings (generated by `tools/region.py`) |
| `esp-idf/main/coast.c`, `coast.h` | Generated map data |
| `tools/region.py` | One-command setup of the map for any area |
| `tools/mkcoast.py` | Coastline to polygon conversion (used by `region.py`) |
| `esp-idf/tools/` | `ota.sh`, `screenshot.sh`, `view.sh` |
| `rust/` | The Rust firmware (see below) |
| `CLAUDE.md` | Hardware notes, pin table, measured screen and touch orientation |

## Tests

`esp-idf/tools/test.sh` builds and runs the host tests with the system C compiler and Python, no board or ESP-IDF needed: ship type and destination formatting, the map projection, the rasterizer (it renders the San Francisco map and compares pixel hashes, so changes to the drawing code cannot silently alter the map) and the coastline pipeline in `tools/mkcoast.py`.

## Limitations

- **Not for navigation.** AIS data here is community-sourced, can be minutes old and can be wrong. Do not use it to steer a vessel.
- **Coverage depends on the feed.** Only ships in range of terrestrial AIS receivers show up, so open-sea traffic is missing. The default feed ([Open Waters](https://openwaters.io/api/ais/)) is an anonymous, free service with rate limits and no uptime guarantee. It relays other feeds, so its terms and availability can change.
- **The QR code** opens `vesselfinder.com/vessels/details/<IMO>`. Only larger ships have an IMO number. Small craft fall back to the VesselFinder map for that MMSI, with no photos.
- **Only San Francisco Bay is configured** out of the box. Other areas follow the steps above.
- Developed and tested on a single board. The "3.5B" variant has a different display and needs another driver.

## Credits

- Ship data: [Open Waters AIS](https://openwaters.io/api/ais/) (relaying other community feeds).
- Map data: © [OpenStreetMap](https://www.openstreetmap.org/copyright) contributors, [ODbL](https://opendatacommons.org/licenses/odbl/). `esp-idf/main/coast.c` is derived from it (or, with the fallback, from public-domain [Natural Earth](https://www.naturalearthdata.com/) data).
- QR links: [VesselFinder](https://www.vesselfinder.com/).
- Libraries: [LVGL](https://lvgl.io/), ESP-IDF and the Espressif components `esp_lvgl_port`, `esp_lcd_st7796`, `esp_lcd_touch_ft5x06`, `esp_websocket_client` and `mdns`.
- Pin mapping from the [Waveshare demos](https://github.com/waveshareteam/ESP32-S3-Touch-LCD-3.5).

## License

[MIT](LICENSE) for the code. The map data in `esp-idf/main/coast.c` is under the ODbL, see above.
