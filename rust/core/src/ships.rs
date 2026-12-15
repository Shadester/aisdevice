//! The ship table: MMSI-keyed, fixed size, ships age out after 10 minutes. Pure (time is passed in), host-tested.
//! Mirrors esp-idf/main/ships.c.
use alloc::vec::Vec;
use heapless::String;

pub const MAX_SHIPS: usize = 400; // SF Bay box holds ~250 ships over 30 min
pub const STALE_US: i64 = 10 * 60 * 1_000_000;

#[derive(Clone, Debug, Default)]
pub struct Ship {
    pub mmsi: u32,
    pub lat: f32,
    pub lon: f32,
    pub sog: f32,
    pub cog: f32,
    pub name: String<21>,
    pub seen_us: i64,
    // particulars from static data / the REST snapshot; 0 or empty = unknown
    pub ship_type: u8,
    /// AIS navigational status, 255 = unknown
    pub nav: u8,
    pub beam: u8,
    pub length: u16,
    /// deg, 0 = unknown
    pub heading: u16,
    pub imo: u32,
    pub draught: f32,
    pub flag: String<3>,
    pub callsign: String<9>,
    pub dest: String<21>,
    pub eta: String<12>,
}

/// Copy `s` into `dst`, cut at capacity, leading spaces and trailing spaces and '@' (AIS padding) removed. Empty input leaves `dst` alone.
pub fn set_str<const N: usize>(dst: &mut String<N>, s: &str) {
    if s.is_empty() {
        return;
    }
    dst.clear();
    for c in s.trim_start_matches(' ').chars() {
        if dst.push(c).is_err() {
            break;
        }
    }
    while dst.ends_with([' ', '@']) {
        dst.pop();
    }
}

/// Fields of one position/static update. `NAN` = not present.
pub struct Position<'a> {
    pub lat: f32,
    pub lon: f32,
    pub sog: f32,
    pub cog: f32,
    pub name: Option<&'a str>,
}

pub struct ShipTable {
    ships: Vec<Ship>,
}

impl Default for ShipTable {
    fn default() -> Self {
        Self::new()
    }
}

impl ShipTable {
    pub fn new() -> Self {
        ShipTable { ships: (0..MAX_SHIPS).map(|_| Ship::default()).collect() }
    }

    // linear scan over 400 entries, fine at ~1 msg/s; hash if the area grows
    fn get(&mut self, mmsi: u32, now_us: i64) -> Option<&mut Ship> {
        let mut free = None;
        for (i, s) in self.ships.iter().enumerate() {
            if s.mmsi == mmsi {
                return Some(&mut self.ships[i]);
            }
            if free.is_none() && (s.mmsi == 0 || now_us - s.seen_us > STALE_US) {
                free = Some(i);
            }
        }
        let i = free?; // table full of fresh ships: drop
        self.ships[i] = Ship { mmsi, nav: 255, ..Ship::default() };
        Some(&mut self.ships[i])
    }

    /// Insert or update. `age_us`: how long ago the data was heard. None if the table is full.
    pub fn upsert(&mut self, mmsi: u32, p: &Position, age_us: i64, now_us: i64) -> Option<&mut Ship> {
        let s = self.get(mmsi, now_us)?;
        let seen = now_us - age_us;
        if seen > s.seen_us {
            s.seen_us = seen; // never make a ship look older than we already know it is
        }
        if (-90.0..=90.0).contains(&p.lat) && (-180.0..=180.0).contains(&p.lon) {
            s.lat = p.lat; // false for NAN and the AIS "unavailable" 91/181
            s.lon = p.lon;
        }
        if p.sog >= 0.0 && p.sog < 102.3 {
            s.sog = p.sog; // 102.3 = unavailable
        }
        if p.cog >= 0.0 && p.cog < 360.0 {
            s.cog = p.cog; // 360 = unavailable
        }
        if let Some(n) = p.name {
            set_str(&mut s.name, n);
        }
        Some(s)
    }

    fn fresh(s: &Ship, now_us: i64) -> bool {
        s.mmsi != 0 && now_us - s.seen_us <= STALE_US
    }

    /// Number of ships heard within the last 10 minutes.
    pub fn count(&self, now_us: i64) -> usize {
        self.ships.iter().filter(|s| Self::fresh(s, now_us)).count()
    }

    /// Fresh ships that have a position.
    pub fn iter_fresh(&self, now_us: i64) -> impl Iterator<Item = &Ship> {
        self.ships.iter().filter(move |s| Self::fresh(s, now_us) && s.lat != 0.0)
    }
}
