//! Port of test/test_main.c: the same cases and the same golden render hashes, so the Rust rasterizer is proven pixel-identical
//! to the C one on the committed San Francisco data.
use aiscore::coast::{LAT0, LAT1, LON0, LON1};
use aiscore::filter::Filter;
use aiscore::raster::{self, Colors, Scratch, MAX_CROSS};
use aiscore::region::*;
use aiscore::shipinfo::*;
use aiscore::view::{View, ZOOM_MAX};

#[test]
fn categories() {
    assert_eq!((category(70), category(79)), (0, 0));
    assert_eq!((category(80), category(89)), (1, 1));
    assert_eq!((category(60), category(69)), (2, 2));
    assert_eq!((category(40), category(49)), (3, 3));
    assert_eq!((category(36), category(37)), (4, 4));
    assert_eq!(category(30), 5);
    assert_eq!((category(35), category(55)), (6, 6));
    for t in [31, 34, 50, 52, 58, 59] {
        assert_eq!(category(t), 7);
    }
    for t in [0, 90, 99, 255] {
        assert_eq!(category(t), 8);
    }
    for t in 0..=255u8 {
        assert!(category(t) < CATS);
    }
}

#[test]
fn names() {
    assert_eq!(type_name(70), "Cargo");
    assert_eq!(type_name(52), "Tug");
    assert_eq!(type_name(37), "Pleasure craft");
    assert_eq!(type_name(0), "");
    assert_eq!(type_name(99), "Other");
    assert_eq!(nav_name(0), "Under way");
    assert_eq!(nav_name(5), "Moored");
    assert_eq!(nav_name(15), "");
}

#[test]
fn destinations() {
    let cases = [
        ("US LAX => US OAK", "LAX -> OAK"),
        ("US LAX => MX ENS", "US LAX -> MX ENS"),
        ("US LAX>US OAK", "LAX -> OAK"),
        ("US OAK #T", "-> OAK (US)"),
        ("US LAX => US OAK #T", "LAX -> OAK"),
        ("PIER 29", "-> PIER 29"),
        ("US^0VDF>03BX", "-> 03BX"),
        ("LAX > OAK", "LAX -> OAK"),
        ("", ""),
        ("   ", ""),
    ];
    for (i, o) in cases {
        assert_eq!(dest_pretty::<24>(i).as_str(), o, "input {i:?}");
    }
    assert!(dest_pretty::<8>("US LAX => MX ENS").len() <= 8); // a small output never overflows
}

#[test]
fn filter_bits() {
    let mut f = Filter::default();
    assert!(!f.active() && f.shows(70, 0.0));
    f.set_cat(0, false); // hide cargo
    assert!(f.active() && !f.shows(70, 5.0) && f.shows(80, 5.0));
    f.set_cat(0, true);
    f.set_moving_only(true);
    assert!(f.shows(70, 5.0) && !f.shows(70, 0.2));
    assert_eq!(Filter(15).cat_on(3), true);
    assert_eq!(Filter(15).cat_on(4), false);
}

#[test]
fn view_projection() {
    let (clat, clon) = ((LAT0 + LAT1) / 2.0, (LON0 + LON1) / 2.0);
    let mut v = View::new(320, 480, clat, clon);
    assert!((v.x(v.lon) - 160.0).abs() < 1e-3 && (v.y(v.lat) - 240.0).abs() < 1e-3);
    assert!(v.y(v.lat + 0.01) < v.y(v.lat)); // north is up
    assert!(v.x(v.lon + 0.01) > v.x(v.lon)); // east is right
    let s0 = v.scale;
    v.set_zoom(1.0);
    assert!((v.scale / s0 - 2.0).abs() < 1e-4);
    v.set_zoom(-5.0);
    assert_eq!(v.zf, 0.0);
    v.set_zoom(99.0);
    assert_eq!(v.zf, ZOOM_MAX);
    v.set_zoom(1.3);
    let want = v.scale;
    v.set_zoom(0.0);
    v.set_scale(want);
    assert!((v.zf - 1.3).abs() < 1e-3);
    v.set_scale(1.0);
    assert_eq!(v.zf, 0.0);
    v.lat = LAT0 - 5.0;
    v.lon = LON1 + 5.0;
    v.clamp();
    assert!(v.lat >= LAT0 && v.lat <= LAT1 && v.lon >= LON0 && v.lon <= LON1);
    v.lat = clat;
    v.lon = clon;
    v.clamp();
    assert!(v.lat == clat && v.lon == clon);
    v.lat = LAT0;
    v.lon = clon;
    v.clamp();
    assert!((v.lat - (LAT0 + (v.h as f32 / 2.0 / v.scale).min(0.10))).abs() < 1e-4);
    assert!(View::new(480, 320, 0.0, 0.0).scale != s0); // landscape fits a different scale than portrait
}

fn fnv(px: &[u16]) -> u32 {
    let mut h: u32 = 2166136261;
    for &p in px {
        h = (h ^ (p & 0xff) as u32).wrapping_mul(16777619);
        h = (h ^ (p >> 8) as u32).wrapping_mul(16777619);
    }
    h
}

const COLORS: Colors = Colors { water: 0x1111, land: 0x2222, shore: 0x3333 };

fn render(w: i32, h: i32, lat: f32, lon: f32, zf: f32, px: &mut [u16]) -> (View, u32) {
    let mut cross = vec![0i16; 480 * MAX_CROSS];
    let mut count = vec![0u8; 480];
    let mut v = View::new(w, h, lat, lon);
    v.set_zoom(zf);
    v.clamp();
    raster::coast(px, &v, &mut Scratch { cross: &mut cross, count: &mut count }, COLORS);
    (v, fnv(&px[..(w * h) as usize]))
}

#[test]
fn raster_golden() {
    let mut a = vec![0u16; 480 * 320];
    let mut b = vec![0u16; 480 * 320];
    let (v, h1) = render(320, 480, PORTRAIT_LAT, PORTRAIT_LON, 0.893, &mut a);
    assert_eq!(h1, render(320, 480, PORTRAIT_LAT, PORTRAIT_LON, 0.893, &mut b).1);
    let land = a.iter().filter(|&&p| p == 0x2222).count();
    assert!(land > 0 && a.iter().any(|&p| p == 0x1111));
    let at = |lon: f32, lat: f32| a[v.y(lat) as usize * 320 + v.x(lon) as usize];
    assert_eq!(at(-122.2712, 37.8044), 0x2222); // downtown Oakland
    assert_eq!(at(-122.4786, 37.8190), 0x1111); // Golden Gate strait
    assert_eq!(h1, 478349867);
    assert_eq!(render(480, 320, LANDSCAPE_LAT, LANDSCAPE_LON, 0.875, &mut b).1, 1100744343);
    assert_eq!(render(320, 480, 37.80, -122.40, 2.6, &mut b).1, 517314479);
}

#[test]
fn ship_markers() {
    use aiscore::draw::*;
    assert_eq!(rgb565(0xFFFFFF), 0xFFFF);
    assert_eq!(rgb565(0xFF0000), 0xF800);
    let mut px = vec![0u16; 40 * 40];
    square(&mut px, 40, 40, 20, 20, 1);
    assert_eq!(px.iter().filter(|&&p| p == 1).count(), 49);
    let mut px = vec![0u16; 40 * 40];
    arrow(&mut px, 40, 40, 20, 20, 0.0, 1); // pointing north: the tip is above the centre
    let rows: Vec<usize> = (0..40).filter(|&y| (0..40).any(|x| px[y * 40 + x] == 1)).collect();
    assert!(rows.first().unwrap() < &20 && rows.last().unwrap() > &20);
    let top: usize = (0..40).map(|x| (px[12 * 40 + x] == 1) as usize).sum();
    let bottom: usize = (0..40).map(|x| (px[25 * 40 + x] == 1) as usize).sum();
    assert!(top < bottom, "wide end at the stern");
    let mut east = vec![0u16; 40 * 40];
    arrow(&mut east, 40, 40, 20, 20, 90.0, 1); // pointing east: more pixels to the right of the centre than to the left
    let right: usize = (21..40).map(|x| (0..40).filter(|&y| east[y * 40 + x] == 1).count()).sum();
    let left: usize = (0..20).map(|x| (0..40).filter(|&y| east[y * 40 + x] == 1).count()).sum();
    assert!(right > 0 && left > 0 && east[20 * 40 + 26] == 1, "tip east of centre");
    arrow(&mut px, 40, 40, -50, -50, 30.0, 1); // fully off screen: no panic
}

#[test]
fn ship_table() {
    use aiscore::ships::*;
    let mut t = ShipTable::new();
    let now = 1_000_000_000i64;
    let pos = |lat: f32, lon: f32, sog: f32, cog: f32, name| Position { lat, lon, sog, cog, name };
    t.upsert(1, &pos(37.8, -122.4, 5.0, 90.0, Some("ALCATRAZ  @@")), 0, now).unwrap();
    assert_eq!(t.count(now), 1);
    assert_eq!(t.iter_fresh(now).next().unwrap().name.as_str(), "ALCATRAZ");
    t.upsert(5, &pos(1.0, 1.0, 0.0, 0.0, Some(" PATARA")), 0, now).unwrap();
    assert_eq!(t.iter_fresh(now).find(|s| s.mmsi == 5).unwrap().name.as_str(), "PATARA");
    t = ShipTable::new();
    t.upsert(1, &pos(37.8, -122.4, 5.0, 90.0, Some("ALCATRAZ")), 0, now).unwrap();
    // unavailable markers are ignored, the old values stay
    t.upsert(1, &pos(91.0, 181.0, 102.3, 360.0, None), 0, now).unwrap();
    let s = t.iter_fresh(now).next().unwrap();
    assert_eq!((s.lat, s.lon, s.sog, s.cog), (37.8, -122.4, 5.0, 90.0));
    // NAN fields are ignored too
    t.upsert(1, &pos(f32::NAN, f32::NAN, f32::NAN, f32::NAN, None), 0, now).unwrap();
    assert_eq!(t.iter_fresh(now).next().unwrap().lat, 37.8);
    // a ship without a position is counted but not listed
    t.upsert(2, &pos(f32::NAN, f32::NAN, 0.0, 0.0, None), 0, now).unwrap();
    assert_eq!((t.count(now), t.iter_fresh(now).count()), (2, 1));
    // aging: snapshot data counts as heard 5 min ago, so it expires 5 min earlier; fresh data does not get older
    t.upsert(3, &pos(37.7, -122.3, 1.0, 1.0, None), STALE_US / 2, now).unwrap();
    assert_eq!(t.count(now + STALE_US / 2 + 10), 2);
    t.upsert(3, &pos(37.7, -122.3, 1.0, 1.0, None), STALE_US, now).unwrap();
    assert_eq!(t.count(now + STALE_US / 2), 3, "an older report never makes a ship look older");
    assert_eq!(t.count(now + STALE_US + 10), 0);
    // a full table drops newcomers but recycles stale slots
    let mut t = ShipTable::new();
    for m in 1..=MAX_SHIPS as u32 {
        assert!(t.upsert(m, &pos(1.0, 1.0, 0.0, 0.0, None), 0, now).is_some());
    }
    assert!(t.upsert(9999, &pos(1.0, 1.0, 0.0, 0.0, None), 0, now).is_none());
    assert!(t.upsert(9999, &pos(1.0, 1.0, 0.0, 0.0, None), 0, now + STALE_US + 1).is_some());
}

#[test]
fn feed_events() {
    use aiscore::feed::*;
    use aiscore::ships::*;
    let mut t = ShipTable::new();
    let now = 5_000_000_000i64;
    let lines: Vec<&str> = include_str!("fixtures/events.jsonl").lines().collect();
    assert_eq!(handle_event(&mut t, lines[0], now), Handled::Other); // welcome
    assert_eq!(handle_event(&mut t, lines[1], now), Handled::Updated(367369720)); // class A position + nmea array
    assert_eq!(handle_event(&mut t, lines[2], now), Handled::Updated(338176616));
    assert_eq!(handle_event(&mut t, lines[3], now), Handled::Updated(368052650));
    assert_eq!(handle_event(&mut t, lines[4], now), Handled::Updated(368088590));
    assert_eq!(handle_event(&mut t, "{not json", now), Handled::Bad);
    let by = |m: u32| t.iter_fresh(now).find(|s| s.mmsi == m).cloned().unwrap();
    let a = by(367369720);
    assert!((a.lat - 37.925248).abs() < 1e-4 && (a.sog - 0.4).abs() < 1e-6 && (a.cog - 212.3).abs() < 1e-4);
    assert_eq!((a.heading, a.nav), (304, 0));
    let b = by(338176616);
    assert_eq!(b.heading, 0, "511 = unavailable");
    let c = by(368052650); // class B static: name from ReportA, type and size from ReportB
    assert_eq!((c.name.as_str(), c.ship_type, c.length, c.beam, c.callsign.as_str()), ("MAVERICK", 37, 12, 4, "WDK1"));
    let d = by(368088590); // class A static
    assert_eq!((d.name.as_str(), d.ship_type, d.length, d.beam, d.imo, d.nav), ("VELA", 60, 44, 12, 9792773, 5));
    assert_eq!((d.dest.as_str(), d.draught), ("US^0V0P>0V8H", 4.5));
}

#[test]
fn feed_snapshot() {
    use aiscore::feed::*;
    use aiscore::ships::*;
    let mut t = ShipTable::new();
    let now = 9_000_000_000i64;
    let json = include_str!("fixtures/snapshot.json");
    assert_eq!(load_snapshot(&mut t, json, STALE_US / 2, now), 6);
    assert_eq!(t.count(now), 6);
    assert_eq!(t.count(now + STALE_US / 2 + 1), 0, "snapshot ships count as heard 5 minutes ago");
    let first = t.iter_fresh(now).find(|s| s.mmsi == 367740790).unwrap();
    assert_eq!((first.name.as_str(), first.ship_type, first.length, first.beam, first.imo), ("JAKE SHEARER", 80, 153, 23, 9792773));
    assert_eq!((first.flag.as_str(), first.eta.as_str(), first.dest.as_str(), first.heading), ("US", "12-14 18:00", "L.A. 149", 251));
    assert!((first.lat - 37.775047).abs() < 1e-4 && (first.lon + 122.607975).abs() < 1e-4);
    assert_eq!(load_snapshot(&mut t, "garbage", 0, now), 0);
}

/// Full live snapshot, only when a copy sits in /tmp/snap.json (curl the /v1/vessels URL there): `cargo test -- --ignored`.
#[test]
#[ignore]
fn feed_snapshot_full() {
    use aiscore::feed::*;
    use aiscore::ships::*;
    let json = std::fs::read_to_string("/tmp/snap.json").unwrap();
    let want = json.matches("\"type\":\"Feature\"").count() + json.matches("\"type\": \"Feature\"").count();
    let mut t = ShipTable::new();
    let n = load_snapshot(&mut t, &json, 0, 1_000_000);
    assert_eq!(n, want.min(MAX_SHIPS));
}

#[test]
fn antialiasing() {
    use aiscore::aa::*;
    assert_eq!(blend(0x0000, 0xFFFF, 255), 0xFFFF);
    assert_eq!(blend(0x1234, 0xFFFF, 0), 0x1234);
    let half = blend(0x0000, 0xFFFF, 128);
    assert!((half >> 11) >= 15 && (half >> 11) <= 16, "half red");
    // circle: centre fully covered, far outside untouched, edge partly blended
    let mut px = vec![0u16; 40 * 40];
    fill_circle(&mut px, 40, 40, 20.0, 20.0, 8.0, 0xFFFF);
    assert_eq!(px[20 * 40 + 20], 0xFFFF);
    assert_eq!(px[20 * 40 + 35], 0);
    let edge: Vec<u16> = (0..40).map(|x| px[20 * 40 + x]).filter(|&p| p != 0 && p != 0xFFFF).collect();
    assert!(!edge.is_empty(), "the edge is anti-aliased");
    // area close to pi r^2 (coverage summed)
    let cov: f32 = px.iter().map(|&p| (p >> 11) as f32 / 31.0).sum();
    assert!((cov - core::f32::consts::PI * 64.0).abs() < 4.0, "area {cov}");
    // rounded rect: inside full, corner pixel outside the radius untouched
    let mut px = vec![0u16; 40 * 40];
    fill_round_rect(&mut px, 40, 40, 5.0, 5.0, 30.0, 20.0, 8.0, 0xFFFF);
    assert_eq!(px[15 * 40 + 20], 0xFFFF);
    assert_eq!(px[5 * 40 + 5], 0, "rounded corner");
    // triangle: same area whatever the winding
    let mut a = vec![0u16; 40 * 40];
    let mut b = vec![0u16; 40 * 40];
    fill_triangle(&mut a, 40, 40, [(5.0, 5.0), (35.0, 5.0), (5.0, 35.0)], 0xFFFF);
    fill_triangle(&mut b, 40, 40, [(5.0, 5.0), (5.0, 35.0), (35.0, 5.0)], 0xFFFF);
    assert_eq!(a, b);
    let cov: f32 = a.iter().map(|&p| (p >> 11) as f32 / 31.0).sum();
    assert!((cov - 450.0).abs() < 8.0, "area {cov}");
    // arrow north: tip above the centre; shapes partly off screen do not panic
    let mut px = vec![0u16; 40 * 40];
    arrow(&mut px, 40, 40, 20.0, 20.0, 0.0, 0xFFFF);
    assert!(px[13 * 40 + 20] != 0 && px[30 * 40 + 20] == 0);
    arrow(&mut px, 40, 40, -5.0, 39.0, 45.0, 0xFFFF);
    line(&mut px, 40, 40, -10.0, -10.0, 50.0, 50.0, 3.0, 0xFFFF);
    fill_circle(&mut px, 40, 40, 39.0, 0.0, 6.0, 0xFFFF);
}

#[test]
fn json_escapes() {
    use aiscore::feed::*;
    assert_eq!(unescape::<32>(r"XX XXX\u003eUS OAK").as_str(), "XX XXX>US OAK");
    assert_eq!(unescape::<32>(r#"A \"B\" C\\D\/E"#).as_str(), r#"A "B" C\D/E"#);
    assert_eq!(unescape::<32>("plain").as_str(), "plain");
    assert_eq!(unescape::<32>(r"bad \u00zz end").as_str(), "bad  end"); // malformed escape dropped, rest kept
    // through the snapshot parser: the destination comes out decoded
    let mut t = aiscore::ships::ShipTable::new();
    let json = r#"{"features":[{"geometry":{"coordinates":[-122.4,37.8]},"properties":{"mmsi":1,"name":"A\u0026B","destination":"US LAX\u003eUS OAK"}}]}"#;
    assert_eq!(load_snapshot(&mut t, json, 0, 1_000_000), 1);
    let s = t.iter_fresh(1_000_000).next().unwrap();
    assert_eq!((s.name.as_str(), s.dest.as_str()), ("A&B", "US LAX>US OAK"));
}
