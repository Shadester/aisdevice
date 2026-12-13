# AIS ship tracker

A pocket-sized live ship map for the **Waveshare ESP32-S3-Touch-LCD-3.5-C**. It shows vessels moving around San Francisco Bay on a 3.5" touch screen, on a map drawn on the device from OpenStreetMap coastline data. Tap a ship to see what it is, where it is going, and scan a QR code to open its page with photos on VesselFinder.

Built with ESP-IDF 5.5 and LVGL 8.4. No phone, PC or cloud account is needed after setup, only Wi-Fi.

| Overview | Tap a ship | Zoomed in |
|:---:|:---:|:---:|
| ![Bay overview](docs/map.png) | ![Ship card with QR code](docs/card.png) | ![Zoomed to the San Francisco waterfront](docs/zoom.png) |

*Screenshots are taken from the running device with `tools/screenshot.sh`.*

## Features

- **Live map.** About 250 ships in the Bay at a time. Moving ships are triangles pointing along their course, ships at rest are squares.
- **Real coastline.** Land is filled from OpenStreetMap polygons, rendered on the device and cached, so panning is smooth.
- **Touch controls.** Drag to pan, pinch or use `+` / `-` to zoom (8x range), tap a ship to select it.
- **Ship card.** Name, type, flag, size, draft, route (`LAX -> OAK`), ETA, navigation status, speed, course, heading and a QR code to the ship's VesselFinder page.
- **Ship list.** All ships, moving ones first, tap a row to jump to that ship on the map.
- **Auto-rotation.** The accelerometer switches between portrait and landscape in all four directions.
- **Over-the-air updates and screenshots** over Wi-Fi, so after the first flash you never need the USB cable.
- **Any area.** One header file and one script retarget it to other waters. See [Show another area](#show-another-area).

## Hardware

- [Waveshare ESP32-S3-Touch-LCD-3.5-C](https://www.waveshare.com/wiki/ESP32-S3-Touch-LCD-3.5) (ESP32-S3, 16 MB flash, 8 MB PSRAM, ST7796 320x480 display, FT6336 touch, QMI8658 IMU). The "-C" camera variant is the one used here. The "3.5B" is a different panel and will not work without driver changes.
- A USB-C cable. The board runs from USB power; no battery is needed.

## Quick start

Requirements: [ESP-IDF 5.5](https://docs.espressif.com/projects/esp-idf/en/v5.5/esp32s3/get-started/), Wi-Fi with internet access, and Python 3 on the machine you flash from.

```sh
git clone https://github.com/Shadester/aisdevice.git
cd aisdevice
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

## Using it

| Gesture | Action |
|---|---|
| Drag | Pan the map |
| Pinch, or `+` / `-` | Zoom |
| Tap a ship | Show its card and QR code |
| Tap empty water | Close the card |
| List button | Open the ship list, tap a row to jump to the ship |

Turn the board to rotate the screen. The default view resets on every rotation.

## Show another area

Everything specific to a place is the coastline data plus one header, [`main/region.h`](main/region.h). Choose a box of roughly 1 to 2 degrees around your area. Bigger boxes cost flash and redraw time (the Bay at 1.3 x 1.1 degrees is about 7,500 polygon points).

1. **Export the coastline** from https://overpass-turbo.eu with this query (your numbers), then *Export > GeoJSON > download*:
   ```
   [out:json][timeout:120];
   way["natural"="coastline"](SOUTH,WEST,NORTH,EAST);
   out geom;
   ```
   If the server refuses you, pick another one in the settings (wrench icon).
2. **Generate the map data.** Use the same box as the query:
   ```sh
   python3 tools/mkcoast.py export.geojson main/coast.c 0.0002 SOUTH WEST NORTH EAST
   ```
   This stitches the coastline ways, clips them to the box and closes them into land polygons (in OSM, land is on the left of a coastline way), then writes `main/coast.c` and `main/coast.h`. The `0.0002` is the simplification tolerance in degrees (about 22 m).
3. **Add self-test points** to `CHECKS` in `tools/mkcoast.py`: a few `(lat, lon, is_land)` you know. The script refuses to write the data if they come out wrong, which catches a wrong box or flipped polygons. Points outside the box are skipped, so with none inside the test checks nothing.
4. **Point the AIS feed at your area** in `main/region.h`: `FEED_S/W/N/E`. Check coverage first:
   `curl "https://ais.openwaters.io/v1/vessels?bbox=S,W,N,E&max_age=30m" | head -c 400` should list vessels. Anonymous use has limits, so a very large box may be rejected.
5. **Set `COS_LAT`** in `region.h` to the cosine of your area's latitude (0.79 at 37.7 N, 0.5 at 60 N).
6. **Set the default view.** Build and flash, pan and zoom to the view you like in portrait, run `tools/view.sh`, and copy the numbers into `PORTRAIT_LAT/LON/SCALE`. Repeat in landscape for `LANDSCAPE_*`. The scale is `fit * 2^zf`, where `zf` comes from `view.sh` and `fit = max(H / (NORTH - SOUTH), W / ((EAST - WEST) * COS_LAT))` with H x W = 480 x 320 (portrait) or 320 x 480 (landscape).

## How it works

```
Open Waters AIS ──websocket + REST──▶ ais.c ──ship table (PSRAM)──▶ map.c ──▶ LVGL ──▶ ST7796
   (JSON)                              Wi-Fi, parsing                 canvas + overlay   display
                                                                      ▲
FT6336 touch ──▶ orient.c (LVGL input, rotation) ─────────────────────┘
QMI8658 IMU  ──▶ orient.c
```

- **Ships.** A websocket subscribed to the area box delivers positions and static data as JSON, and a REST snapshot every 10 minutes fills in names, types and destinations that ships only broadcast every few minutes. Ships not heard from for 10 minutes drop off.
- **Map.** The land polygons are filled with an even-odd scanline fill into a cached canvas in PSRAM and redrawn only when the view changes. Ships are drawn on a transparent layer above it, so they update without re-rendering the map.
- **Screen.** Rotation is done in hardware by the panel, so it costs no CPU. The ship list is one custom-drawn object that only draws visible rows, which keeps it instant with hundreds of ships.

| Path | Purpose |
|---|---|
| `main/main.c` | Display, touch controller and LVGL bring-up |
| `main/ais.c` | Wi-Fi, AIS feed, ship table |
| `main/map.c` | Map rendering, pan/zoom, ship list, ship card |
| `main/orient.c` | Touch input and auto-rotation |
| `main/web.c` | OTA, screenshot and view endpoints |
| `main/region.h` | Area settings |
| `main/coast.c`, `coast.h` | Generated map data |
| `tools/` | `mkcoast.py`, `ota.sh`, `screenshot.sh`, `view.sh` |
| `CLAUDE.md` | Hardware notes, pin table, measured screen and touch orientation |

## Limitations

- **Not for navigation.** AIS data here is community-sourced, can be minutes old and can be wrong. Do not use it to steer a vessel.
- **Coverage depends on the feed.** Only ships in range of terrestrial AIS receivers show up, so open-sea traffic is missing. The default feed ([Open Waters](https://openwaters.io/api/ais/)) is an anonymous, free service with rate limits and no uptime guarantee. It relays other feeds, so its terms and availability can change.
- **The QR code** opens `vesselfinder.com/vessels/details/<IMO>`. Only larger ships have an IMO number. Small craft fall back to the VesselFinder map for that MMSI, with no photos.
- **Only San Francisco Bay is configured** out of the box. Other areas follow the steps above.
- Developed and tested on a single board. The "3.5B" variant has a different display and needs another driver.

## Credits

- Ship data: [Open Waters AIS](https://openwaters.io/api/ais/) (relaying other community feeds).
- Map data: © [OpenStreetMap](https://www.openstreetmap.org/copyright) contributors, [ODbL](https://opendatacommons.org/licenses/odbl/). `main/coast.c` is derived from it.
- QR links: [VesselFinder](https://www.vesselfinder.com/).
- Libraries: [LVGL](https://lvgl.io/), ESP-IDF and the Espressif components `esp_lvgl_port`, `esp_lcd_st7796`, `esp_lcd_touch_ft5x06`, `esp_websocket_client` and `mdns`.
- Pin mapping from the [Waveshare demos](https://github.com/waveshareteam/ESP32-S3-Touch-LCD-3.5).

## License

[MIT](LICENSE) for the code. The map data in `main/coast.c` is under the ODbL, see above.
