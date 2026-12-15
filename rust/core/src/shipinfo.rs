//! Presentation helpers for ship data: AIS type codes, status names and destination text.
use core::fmt::Write;
use heapless::String;

/// Filter categories.
pub const CATS: usize = 9;

pub const CAT_NAMES: [&str; CATS] =
    ["Cargo", "Tanker", "Passenger", "High-speed craft", "Sailing & pleasure", "Fishing", "Military & law", "Tug & service", "Other / unknown"];

/// Marker colour per category (0xRRGGBB), chosen to stay apart for the common kinds of colour blindness: the pairs that are hard to
/// tell (cargo teal vs tanker red, orange vs gold) also differ in lightness, and cargo is a blue-green rather than a plain green.
pub const CAT_COLORS: [u32; CATS] = [0x00796B, 0xC62828, 0x1565C0, 0xEF6C00, 0x8E24AA, 0x6D4C41, 0x455A64, 0xF9A825, 0x757575];

/// Category 0..CATS-1 for an AIS ship type code (unknown types: the last category).
pub fn category(t: u8) -> usize {
    match t {
        70..=79 => 0,
        80..=89 => 1,
        60..=69 => 2,
        40..=49 => 3,
        36 | 37 => 4,
        30 => 5,
        35 | 55 => 6,
        31..=34 | 50..=54 | 58 | 59 => 7,
        _ => 8, // other, and not yet known (the type arrives with the static data)
    }
}

/// Short text for an AIS ship type code, "" when unknown.
pub fn type_name(t: u8) -> &'static str {
    match t {
        30 => "Fishing",
        31 | 32 => "Towing",
        33 => "Dredger",
        34 => "Diving ops",
        35 => "Military",
        36 => "Sailing",
        37 => "Pleasure craft",
        50 => "Pilot",
        51 => "Search & rescue",
        52 => "Tug",
        53 => "Port tender",
        54 => "Anti-pollution",
        55 => "Law enforcement",
        58 => "Medical",
        40..=49 => "High-speed craft",
        60..=69 => "Passenger",
        70..=79 => "Cargo",
        80..=89 => "Tanker",
        0 => "",
        _ => "Other",
    }
}

/// AIS navigational status text, "" when not available.
pub fn nav_name(n: u8) -> &'static str {
    const NAMES: [&str; 9] =
        ["Under way", "At anchor", "Not under command", "Restricted manoeuvre", "Constrained by draught", "Moored", "Aground", "Fishing", "Under sail"];
    NAMES.get(n as usize).copied().unwrap_or("")
}

fn is_locode(s: &str) -> bool {
    // "US OAK"
    let b = s.as_bytes();
    b.len() == 6 && b[2] == b' ' && b[0].is_ascii_uppercase() && b[1].is_ascii_uppercase() && (b[3].is_ascii_uppercase() || b[3].is_ascii_digit())
        && b[4].is_ascii_uppercase() && b[5].is_ascii_uppercase()
}

/// Destination text for the card. AIS destinations are free text: "US LAX => US OAK" (route), "US OAK" (UN/LOCODE),
/// "PIER 29". A route becomes "LAX -> OAK" (country kept only when it differs), a lone destination "-> OAK (US)".
/// Input is cut at 23 bytes like the C original; non-ASCII is not expected (AIS uses 6-bit ASCII).
pub fn dest_pretty<const N: usize>(raw: &str) -> String<N> {
    let mut out = String::new();
    let raw = &raw.as_bytes()[..raw.len().min(23)];
    let mut tmp = core::str::from_utf8(raw).unwrap_or("");
    if let Some(i) = tmp.find('#') {
        tmp = &tmp[..i]; // trailing flags such as "US OAK #T"
    }
    tmp = tmp.trim_end_matches(' ');
    let (left, right) = match tmp.rfind('>') {
        Some(i) => (tmp[..i].trim_end_matches(['=', ' ']), &tmp[i + 1..]),
        None => ("", tmp),
    };
    let right = right.trim_start_matches(' ');
    let left = left.trim_start_matches(' ');
    // "US^0VDF" style left parts are not worth showing
    let junk = left.bytes().any(|c| !c.is_ascii_alphanumeric() && c != b' ');
    let _ = if right.is_empty() {
        Ok(())
    } else if is_locode(left) && is_locode(right) {
        if left[..2] == right[..2] {
            write!(out, "{} -> {}", &left[3..], &right[3..])
        } else {
            write!(out, "{} -> {}", left, right)
        }
    } else if !left.is_empty() && !junk {
        write!(out, "{} -> {}", left, right)
    } else if is_locode(right) {
        write!(out, "-> {} ({})", &right[3..], &right[..2])
    } else {
        write!(out, "-> {}", right)
    };
    out
}
