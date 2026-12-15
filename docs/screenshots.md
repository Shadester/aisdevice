# Screenshots

Taken from the running device over Wi-Fi with `tools/screenshot.sh`. The orientation is switched with the debug endpoint `GET /rotate?rot=0|1|2|3|auto` (both firmwares), so no turning of the board is needed. First the Rust firmware, then the ESP-IDF (C) one: same board, same data, so the differences are in the drawing (the Rust version has anti-aliased buttons and shapes; both use Montserrat at 14 px).

## Rust firmware

### Landscape

| Overview | Tap a ship | Zoomed in |
|:---:|:---:|:---:|
| ![](rust/landscape-map.png) | ![](rust/landscape-card.png) | ![](rust/landscape-zoom.png) |
| Triangles are moving ships, squares are still; the color is the ship type | Card with details and a QR code to the ship's VesselFinder page; the selected ship has a black outline | Zoomed in on the San Francisco waterfront |

| Ship list | Filter page |
|:---:|:---:|
| ![](rust/landscape-list.png) | ![](rust/landscape-filter.png) |
| Moving ships first, fastest at the top | One switch per category, with the marker color and the count of ships around right now |

### Portrait

| Overview | Tap a ship | Zoomed in |
|:---:|:---:|:---:|
| ![](rust/portrait-map.png) | ![](rust/portrait-card.png) | ![](rust/portrait-zoom.png) |

| Ship list | Filter page |
|:---:|:---:|
| ![](rust/portrait-list.png) | ![](rust/portrait-filter.png) |

### Filtering to cargo ships only

| Filter page | Map | List |
|:---:|:---:|:---:|
| ![](rust/portrait-filter-cargo.png) | ![](rust/portrait-map-cargo.png) | ![](rust/portrait-list-cargo.png) |
| Only "Cargo" is switched on | The map shows only cargo ships | The list shows the same ships |

## ESP-IDF firmware (C)

### Landscape

| Overview | Tap a ship | Zoomed in |
|:---:|:---:|:---:|
| ![](esp-idf/landscape-map.png) | ![](esp-idf/landscape-card.png) | ![](esp-idf/landscape-zoom.png) |
| Triangles are moving ships, squares are still; the color is the ship type | Card with details and a QR code to the ship's VesselFinder page; the selected ship has a black outline | Zoomed in on the San Francisco waterfront |

| Ship list | Filter page |
|:---:|:---:|
| ![](esp-idf/landscape-list.png) | ![](esp-idf/landscape-filter.png) |
| Moving ships first, fastest at the top | One switch per category, with the marker color and the count of ships around right now |

### Portrait

| Overview | Tap a ship | Zoomed in |
|:---:|:---:|:---:|
| ![](esp-idf/portrait-map.png) | ![](esp-idf/portrait-card.png) | ![](esp-idf/portrait-zoom.png) |

| Ship list | Filter page |
|:---:|:---:|
| ![](esp-idf/portrait-list.png) | ![](esp-idf/portrait-filter.png) |

### Filtering to cargo ships only

| Filter page | Map | List |
|:---:|:---:|:---:|
| ![](esp-idf/portrait-filter-cargo.png) | ![](esp-idf/portrait-map-cargo.png) | ![](esp-idf/portrait-list-cargo.png) |
| Only "Cargo" is switched on | The map shows only cargo ships | The list shows the same ships |

