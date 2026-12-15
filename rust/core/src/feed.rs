//! Parsing of the Open Waters feed: websocket events (aisstream-style JSON) and the REST snapshot (GeoJSON).
//! Pure and host-tested against real samples. Mirrors esp-idf/main/feed.c.
use serde::Deserialize;

use crate::ships::{set_str, Position, Ship, ShipTable};

/// serde-json-core hands out borrowed strings without processing escapes ("\u003e" stays six characters). Decode them:
/// `\uXXXX` (BMP), `\"`, `\\`, `\/`, `\n`, `\t`, `\r`, `\b`, `\f`. Anything malformed is copied as is.
pub fn unescape<const N: usize>(raw: &str) -> heapless::String<N> {
    let mut out = heapless::String::new();
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        let decoded = if c != '\\' {
            Some(c)
        } else {
            match chars.next() {
                Some('u') => {
                    let hex: heapless::String<4> = chars.by_ref().take(4).collect();
                    u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32)
                }
                Some('n') => Some('\n'),
                Some('t') => Some('\t'),
                Some('r') => Some('\r'),
                Some('b') | Some('f') => Some(' '),
                other => other, // \" \\ \/ and anything unknown: the character itself
            }
        };
        if let Some(d) = decoded {
            if out.push(d).is_err() {
                break;
            }
        }
    }
    out
}

fn set_json<const N: usize>(dst: &mut heapless::String<N>, raw: &str) {
    set_str(dst, &unescape::<64>(raw));
}

// ---- websocket events ----

#[derive(Deserialize)]
struct Event<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    mmsi: Option<f64>,
    lat: Option<f32>,
    lon: Option<f32>,
    message: Option<Message<'a>>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase")]
struct Message<'a> {
    sog: Option<f32>,
    cog: Option<f32>,
    true_heading: Option<f32>,
    navigational_status: Option<f32>,
    name: Option<&'a str>,
    report_a: Option<ReportA<'a>>,
    report_b: Option<ReportB<'a>>,
    #[serde(rename = "Type")]
    ship_type: Option<f32>,
    dimension: Option<Dimension>,
    imo_number: Option<f32>,
    maximum_static_draught: Option<f32>,
    call_sign: Option<&'a str>,
    destination: Option<&'a str>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ReportA<'a> {
    name: Option<&'a str>,
}

/// Class B static part B carries type, dimensions and call sign.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ReportB<'a> {
    ship_type: Option<f32>,
    call_sign: Option<&'a str>,
    dimension: Option<Dimension>,
}

#[derive(Deserialize, Default, Clone, Copy)]
#[serde(rename_all = "PascalCase")]
struct Dimension {
    a: Option<f32>,
    b: Option<f32>,
    c: Option<f32>,
    d: Option<f32>,
}

fn pos(v: Option<f32>) -> Option<f32> {
    v.filter(|&x| x > 0.0)
}

fn apply_dimension(s: &mut Ship, d: Dimension) {
    let (a, b, c, dd) = (d.a.unwrap_or(0.0), d.b.unwrap_or(0.0), d.c.unwrap_or(0.0), d.d.unwrap_or(0.0));
    if a + b > 0.0 {
        s.length = (a + b) as u16;
        s.beam = (c + dd) as u8;
    }
}

/// Outcome of one websocket frame.
#[derive(Debug, PartialEq)]
pub enum Handled {
    /// A ship was inserted or updated.
    Updated(u32),
    /// Not a ship event (welcome, error, ...): carries nothing, the caller may log the raw text.
    Other,
    /// The table was full.
    Dropped,
    /// Invalid JSON.
    Bad,
}

/// Apply one websocket text frame to the table. Unknown fields (the bulky `nmea` array, ...) are skipped.
pub fn handle_event(table: &mut ShipTable, json: &str, now_us: i64) -> Handled {
    let Ok((ev, _)) = serde_json_core::from_str::<Event>(json) else { return Handled::Bad };
    let (Some(mmsi), "event") = (ev.mmsi, ev.kind) else { return Handled::Other };
    let m = ev.message.unwrap_or_default();
    let name_raw = m.name.or_else(|| m.report_a.as_ref().and_then(|a| a.name));
    let name_buf: Option<heapless::String<32>> = name_raw.map(unescape);
    let name = name_buf.as_deref();
    let p = Position {
        lat: ev.lat.unwrap_or(f32::NAN),
        lon: ev.lon.unwrap_or(f32::NAN),
        sog: m.sog.unwrap_or(f32::NAN),
        cog: m.cog.unwrap_or(f32::NAN),
        name,
    };
    let Some(s) = table.upsert(mmsi as u32, &p, 0, now_us) else { return Handled::Dropped };
    // class B static part B carries type/dimensions/callsign inside ReportB
    let (ty, dim, call) = match &m.report_b {
        Some(rb) => (rb.ship_type, rb.dimension, rb.call_sign),
        None => (m.ship_type, m.dimension, m.call_sign),
    };
    if let Some(t) = pos(ty) {
        s.ship_type = t as u8;
    }
    if let Some(d) = dim {
        apply_dimension(s, d);
    }
    if let Some(i) = pos(m.imo_number) {
        s.imo = i as u32;
    }
    if let Some(d) = pos(m.maximum_static_draught) {
        s.draught = d;
    }
    if let Some(h) = m.true_heading.filter(|&h| h > 0.0 && h < 360.0) {
        s.heading = h as u16;
    }
    if let Some(n) = m.navigational_status {
        s.nav = n as u8;
    }
    if let Some(c) = call {
        set_json(&mut s.callsign, c);
    }
    if let Some(d) = m.destination {
        set_json(&mut s.dest, d);
    }
    Handled::Updated(mmsi as u32)
}

// ---- REST snapshot ----

#[derive(Deserialize)]
struct Feature<'a> {
    #[serde(borrow)]
    properties: Properties<'a>,
    geometry: Geometry,
}

#[derive(Deserialize)]
struct Geometry {
    coordinates: [f64; 2], // lon, lat
}

#[derive(Deserialize)]
struct Properties<'a> {
    mmsi: Option<f64>,
    name: Option<&'a str>,
    kind: Option<&'a str>,
    sog: Option<f32>,
    cog: Option<f32>,
    #[serde(rename = "type")]
    ship_type: Option<f32>,
    length: Option<f32>,
    beam: Option<f32>,
    draught: Option<f32>,
    imo: Option<f64>,
    heading: Option<f32>,
    nav_status: Option<f32>,
    flag: Option<&'a str>,
    callsign: Option<&'a str>,
    destination: Option<&'a str>,
    eta: Option<&'a str>,
}

/// Calls `f` with the text of each object in the top-level `"features"` array. Scanning instead of deserializing the whole
/// document keeps memory flat: the REST answer is 100 to 300 KB.
fn features(json: &str, mut f: impl FnMut(&str)) {
    let Some(start) = json.find("\"features\"") else { return };
    let b = json.as_bytes();
    let mut i = start;
    while i < b.len() && b[i] != b'[' {
        i += 1;
    }
    let (mut depth, mut obj_start, mut in_str, mut esc) = (0i32, 0usize, false, false);
    for (k, &c) in b.iter().enumerate().skip(i + 1) {
        if in_str {
            match (esc, c) {
                (true, _) => esc = false,
                (false, b'\\') => esc = true,
                (false, b'"') => in_str = false,
                _ => {}
            }
            continue;
        }
        match c {
            b'"' => in_str = true,
            b'{' => {
                if depth == 0 {
                    obj_start = k;
                }
                depth += 1;
            }
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    f(&json[obj_start..=k]);
                }
            }
            b']' if depth == 0 => return,
            _ => {}
        }
    }
}

/// Load a REST snapshot (`/v1/vessels`). `age_us` is how long ago to assume the data was heard. Returns the number of vessels stored.
pub fn load_snapshot(table: &mut ShipTable, json: &str, age_us: i64, now_us: i64) -> usize {
    let mut n = 0;
    features(json, |obj| {
        let Ok((feat, _)) = serde_json_core::from_str::<Feature>(obj) else { return };
        let p = feat.properties;
        let Some(mmsi) = p.mmsi else { return };
        if p.kind.is_some_and(|k| k != "vessel") {
            return;
        }
        let [lon, lat] = feat.geometry.coordinates;
        let name: Option<heapless::String<32>> = p.name.map(unescape);
        let position = Position {
            lat: lat as f32,
            lon: lon as f32,
            sog: p.sog.unwrap_or(f32::NAN),
            cog: p.cog.unwrap_or(f32::NAN),
            name: name.as_deref(),
        };
        let Some(s) = table.upsert(mmsi as u32, &position, age_us, now_us) else { return };
        if let Some(t) = pos(p.ship_type) {
            s.ship_type = t as u8;
        }
        if let Some(v) = pos(p.length) {
            s.length = v as u16;
        }
        if let Some(v) = pos(p.beam) {
            s.beam = v as u8;
        }
        if let Some(v) = pos(p.draught) {
            s.draught = v;
        }
        if let Some(v) = p.imo.filter(|&v| v > 0.0) {
            s.imo = v as u32;
        }
        if let Some(h) = p.heading.filter(|&h| h > 0.0 && h < 360.0) {
            s.heading = h as u16;
        }
        if let Some(v) = p.nav_status {
            s.nav = v as u8;
        }
        if let Some(v) = p.flag {
            set_json(&mut s.flag, v);
        }
        if let Some(v) = p.callsign {
            set_json(&mut s.callsign, v);
        }
        if let Some(v) = p.destination {
            set_json(&mut s.dest, v);
        }
        if let Some(v) = p.eta {
            set_json(&mut s.eta, v);
        }
        n += 1;
    });
    n
}
