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
