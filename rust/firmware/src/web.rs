//! HTTP server on port 80, same endpoints as the C firmware: `GET /screenshot` (BMP) and `POST /ota`. Every request needs the
//! header `X-Token: <OTA_TOKEN>` (from main/secrets.h). Plain HTTP on the LAN, like the C version.
use alloc::{vec, vec::Vec};

use embassy_net::{tcp::TcpSocket, Stack};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, channel::Channel, mutex::Mutex};
use embassy_time::{Duration, Timer};
use embedded_io_async::Write;
use esp_bootloader_esp_idf::{ota::OtaImageState, ota_updater::OtaUpdater, partitions::PARTITION_TABLE_MAX_LEN};
use esp_storage::FlashStorage;
use log::{info, warn};

const TOKEN: &str = env!("OTA_TOKEN");
const SECTOR: usize = 4096;

/// The frame that is on the display (RGB565), shared with the UI for screenshots.
pub static FRAME: Mutex<CriticalSectionRawMutex, Vec<u16>> = Mutex::new(Vec::new());
pub static FLASH: Mutex<CriticalSectionRawMutex, Option<FlashStorage<'static>>> = Mutex::new(None);

// ---- flash writes with two cores ----
//
// The UI core runs code from flash, so it must not run while flash is erased or written. esp-storage's auto-park stalls
// the other core in hardware wherever it is; when that was inside a critical section (the I2C bus lock, taken every 5 ms),
// the writing core then waited for that lock forever and the board hung. Instead the UI core parks itself at a safe
// point: `ui_park_point` spins in RAM with interrupts off until the write is done. All flash writes happen on core 0.

use core::sync::atomic::{AtomicBool, Ordering::{Acquire, Release}};
static PARK_REQ: AtomicBool = AtomicBool::new(false);
static PARK_ACK: AtomicBool = AtomicBool::new(false);
pub static UI_RUNNING: AtomicBool = AtomicBool::new(false);

/// Called by the UI loop on core 1 between frames.
pub fn ui_park_point() {
    if PARK_REQ.load(Acquire) {
        park_in_ram();
    }
}

#[esp_hal::ram]
fn park_in_ram() {
    // interrupts off on this core only (not the global critical section, which the other core needs)
    let ps: u32;
    unsafe { core::arch::asm!("rsil {0}, 15", out(reg) ps) };
    PARK_ACK.store(true, Release);
    while PARK_REQ.load(Acquire) {
        core::hint::spin_loop();
    }
    PARK_ACK.store(false, Release);
    unsafe { core::arch::asm!("wsr.ps {0}", "rsync", in(reg) ps) };
}

/// Run `f` (a flash erase/write) with the UI core parked. Core 0 only. Waits at most ~1 s for the UI to reach its park point
/// (a frame takes ~150 ms).
pub fn with_ui_parked<R>(f: impl FnOnce() -> R) -> R {
    if !UI_RUNNING.load(Acquire) {
        return f();
    }
    PARK_REQ.store(true, Release);
    let t = embassy_time::Instant::now();
    while !PARK_ACK.load(Acquire) {
        if t.elapsed() > Duration::from_secs(1) {
            warn!("ui core did not park, writing anyway");
            break;
        }
        core::hint::spin_loop();
    }
    let r = f();
    PARK_REQ.store(false, Release);
    r
}
/// Debug commands for the UI: the main loop applies them. The HTTP side only queues them.
pub enum Cmd {
    Select(u32),
    Page(crate::ui::Page),
    View(f32, f32, f32),
    /// None = the moving-only switch
    Filter(Option<usize>, bool),
}
pub static CMDS: Channel<CriticalSectionRawMutex, Cmd, 4> = Channel::new();
/// Current view and filter mask as JSON, refreshed by the main loop after each redraw.
pub static VIEW_JSON: Mutex<CriticalSectionRawMutex, heapless::String<200>> = Mutex::new(heapless::String::new());
pub static FILTER_MASK: core::sync::atomic::AtomicU16 = core::sync::atomic::AtomicU16::new(0);

/// Current screen size (changes with rotation): width in the high 16 bits, height in the low 16.
pub static DIMS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(320 << 16 | 480);

struct Request {
    method: heapless::String<8>,
    path: heapless::String<64>,
    authorized: bool,
    content_length: usize,
    /// bytes after the headers that were already read (start of the body)
    body_start: usize,
    filled: usize,
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |acc, (x, y)| acc | (x ^ y)) == 0
}

async fn read_request(sock: &mut TcpSocket<'_>, buf: &mut [u8]) -> Result<Request, &'static str> {
    let mut filled = 0;
    let end = loop {
        let n = sock.read(&mut buf[filled..]).await.map_err(|_| "read")?;
        if n == 0 {
            return Err("closed");
        }
        filled += n;
        if let Some(p) = buf[..filled].windows(4).position(|w| w == b"\r\n\r\n") {
            break p;
        }
        if filled == buf.len() {
            return Err("header too large");
        }
    };
    let head = core::str::from_utf8(&buf[..end]).map_err(|_| "bad header")?;
    let mut lines = head.split("\r\n");
    let mut first = lines.next().ok_or("empty")?.split(' ');
    let mut req = Request {
        method: heapless::String::new(),
        path: heapless::String::new(),
        authorized: false,
        content_length: 0,
        body_start: end + 4,
        filled,
    };
    req.method.push_str(first.next().ok_or("no method")?).map_err(|_| "method")?;
    req.path.push_str(first.next().ok_or("no path")?).map_err(|_| "path too long")?;
    for line in lines {
        let Some((k, v)) = line.split_once(':') else { continue };
        let v = v.trim();
        if k.eq_ignore_ascii_case("x-token") {
            req.authorized = constant_time_eq(v.as_bytes(), TOKEN.as_bytes());
        } else if k.eq_ignore_ascii_case("content-length") {
            req.content_length = v.parse().unwrap_or(0);
        }
    }
    Ok(req)
}

async fn respond(sock: &mut TcpSocket<'_>, status: &str, ctype: &str, body: &[u8]) -> Result<(), &'static str> {
    let head = alloc::format!("HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
    sock.write_all(head.as_bytes()).await.map_err(|_| "write")?;
    sock.write_all(body).await.map_err(|_| "write")?;
    sock.flush().await.map_err(|_| "flush")
}

#[embassy_executor::task(pool_size = 2)]
pub async fn http_task(stack: Stack<'static>) {
    stack.wait_config_up().await;
    let mut rx = crate::mem::psram(4096);
    let mut tx = crate::mem::psram(4096);
    let mut buf = crate::mem::psram(2048);
    // one socket per task, reused: creating a socket per request leaked stack socket slots
    let mut sock = TcpSocket::new(stack, &mut rx, &mut tx);
    sock.set_timeout(Some(Duration::from_secs(30)));
    loop {
        if let Err(e) = sock.accept(80).await {
            warn!("http accept: {e:?} (state {:?})", sock.state());
            sock.abort();
            Timer::after(Duration::from_millis(100)).await;
            continue;
        }
        info!("http: accepted from {:?}", sock.remote_endpoint());
        if let Err(e) = handle(&mut sock, &mut buf).await {
            warn!("http: {e}");
        }
        info!("http: done");
        // every handler flushed its response already, so dropping the connection loses nothing. (A graceful close() plus
        // flush() hung here for good when the peer did not answer the FIN.)
        sock.abort();
        Timer::after(Duration::from_millis(10)).await;
    }
}

async fn handle(sock: &mut TcpSocket<'_>, buf: &mut [u8]) -> Result<(), &'static str> {
    let req = read_request(sock, buf).await?;
    info!("http: {} {}", req.method.as_str(), req.path.as_str());
    if !req.authorized {
        return respond(sock, "401 Unauthorized", "text/plain", b"bad token\n").await;
    }
    let path = req.path.split('?').next().unwrap_or("");
    match (req.method.as_str(), path) {
        ("GET", "/screenshot") => screenshot(sock).await,
        ("POST", "/ota") => ota(sock, &req, buf).await,
        ("GET", "/view") => {
            let q = query(&req.path);
            if let (Some(lat), Some(lon), Some(zf)) = (q_f32(q, "lat"), q_f32(q, "lon"), q_f32(q, "zf")) {
                CMDS.send(Cmd::View(lat, lon, zf)).await;
                Timer::after(Duration::from_millis(400)).await; // let the UI apply it before reading back
            }
            let json = VIEW_JSON.lock().await.clone();
            respond(sock, "200 OK", "application/json", json.as_bytes()).await
        }
        ("GET", "/status") => {
            use crate::feed::stats::*;
            use core::sync::atomic::Ordering::Relaxed;
            let now = crate::feed::now_us();
            let age = |t: u32| if t == 0 { -1 } else { now / 1_000_000 + 1 - t as i64 };
            let ships = crate::feed::SHIPS.lock().await.as_ref().map_or(0, |t| t.count(now));
            let json = alloc::format!(
                "{{\"uptime_s\":{},\"ships\":{},\"ws_step\":{},\"ws_connects\":{},\"ws_events\":{},\"ws_last_s\":{},\"snap_step\":{},\"snap_ok\":{},\"snap_fail\":{},\"snap_vessels\":{},\"snap_last_s\":{},\"heap_free\":{},\"heap_internal_free\":{},\"wifi_attempts\":{},\"wifi_joined_s\":{},\"ip_s\":{},\"wifi_last_fail\":\"{}\",\"tls_ms\":{},\"tls_fail\":{}}}\n",
                now / 1_000_000, ships, WS_STEP.load(Relaxed), WS_CONNECTS.load(Relaxed), WS_EVENTS.load(Relaxed), age(WS_LAST_S.load(Relaxed)),
                SNAP_STEP.load(Relaxed), SNAP_OK.load(Relaxed), SNAP_FAIL.load(Relaxed), SNAP_VESSELS.load(Relaxed), age(SNAP_LAST_S.load(Relaxed)),
                esp_alloc::HEAP.free(), esp_alloc::HEAP.free_caps(esp_alloc::MemoryCapability::Internal.into()),
                crate::net::stats::ATTEMPTS.load(Relaxed), crate::net::stats::JOINED_S.load(Relaxed), crate::net::stats::IP_S.load(Relaxed),
                crate::net::stats::LAST_FAIL.lock(|s| s.borrow().clone()),
                TLS_MS.load(Relaxed), TLS_FAIL.load(Relaxed)
            );
            respond(sock, "200 OK", "application/json", json.as_bytes()).await
        }
        ("GET", "/select") => match q_str(query(&req.path), "mmsi").and_then(|m| m.parse::<u32>().ok()) {
            Some(m) => {
                CMDS.send(Cmd::Select(m)).await;
                respond(sock, "200 OK", "text/plain", b"ok\n").await
            }
            None => respond(sock, "400 Bad Request", "text/plain", b"need ?mmsi=\n").await,
        },
        ("GET", "/page") => {
            use crate::ui::Page;
            let page = match q_str(query(&req.path), "name") {
                Some("map") => Page::Map,
                Some("list") => Page::List,
                Some("filter") => Page::Filter,
                _ => return respond(sock, "400 Bad Request", "text/plain", b"need ?name=map|list|filter\n").await,
            };
            CMDS.send(Cmd::Page(page)).await;
            respond(sock, "200 OK", "text/plain", b"ok\n").await
        }
        ("GET", "/filter") => {
            let q = query(&req.path);
            if let (Some(cat), Some(on)) = (q_str(q, "cat"), q_str(q, "on")) {
                let cat = if cat == "moving" { None } else { cat.parse().ok() };
                CMDS.send(Cmd::Filter(cat, on == "1")).await;
                Timer::after(Duration::from_millis(400)).await;
            }
            let json = alloc::format!("{{\"mask\":{}}}\n", FILTER_MASK.load(core::sync::atomic::Ordering::Relaxed));
            respond(sock, "200 OK", "application/json", json.as_bytes()).await
        }
        _ => respond(sock, "404 Not Found", "text/plain", b"not found\n").await,
    }
}

fn query(path: &str) -> &str {
    path.split_once('?').map_or("", |(_, q)| q)
}

fn q_str<'a>(q: &'a str, key: &str) -> Option<&'a str> {
    q.split('&').find_map(|kv| kv.split_once('=').filter(|(k, _)| *k == key).map(|(_, v)| v))
}

fn q_f32(q: &str, key: &str) -> Option<f32> {
    q_str(q, key)?.parse().ok()
}

fn put32(p: &mut [u8], v: u32) {
    p.copy_from_slice(&v.to_le_bytes());
}

/// The composed frame as a top-down 24-bit BMP.
#[allow(non_snake_case)]
async fn screenshot(sock: &mut TcpSocket<'_>) -> Result<(), &'static str> {
    let dims = DIMS.load(core::sync::atomic::Ordering::Relaxed);
    let (W, H) = ((dims >> 16) as usize, (dims & 0xffff) as usize);
    let frame: Vec<u16> = FRAME.lock().await.iter().take(W * H).copied().collect(); // copy, so the UI is not blocked while the bytes go out over Wi-Fi
    if frame.len() != W * H {
        return respond(sock, "503 Service Unavailable", "text/plain", b"no frame yet\n").await;
    }
    let row = (W * 3 + 3) & !3;
    let mut hdr = [0u8; 54];
    hdr[0] = b'B';
    hdr[1] = b'M';
    put32(&mut hdr[2..6], (54 + row * H) as u32);
    put32(&mut hdr[10..14], 54);
    put32(&mut hdr[14..18], 40);
    put32(&mut hdr[18..22], W as u32);
    put32(&mut hdr[22..26], (-(H as i32)) as u32); // negative height = top-down
    hdr[26] = 1;
    hdr[28] = 24;
    put32(&mut hdr[34..38], (row * H) as u32);
    let head = alloc::format!("HTTP/1.1 200 OK\r\nContent-Type: image/bmp\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", 54 + row * H);
    sock.write_all(head.as_bytes()).await.map_err(|_| "write")?;
    sock.write_all(&hdr).await.map_err(|_| "write")?;
    let mut out = vec![0u8; row * 8];
    for rows in frame.chunks(W * 8) {
        let mut o = 0;
        for &p in rows {
            let (r5, g6, b5) = ((p >> 11) as u8, ((p >> 5) & 0x3f) as u8, (p & 0x1f) as u8);
            out[o] = b5 << 3 | b5 >> 2;
            out[o + 1] = g6 << 2 | g6 >> 4;
            out[o + 2] = r5 << 3 | r5 >> 2;
            o += 3;
        }
        sock.write_all(&out[..o]).await.map_err(|_| "write")?;
    }
    sock.flush().await.map_err(|_| "flush")
}

/// Write the uploaded image to the inactive OTA slot, switch to it and reboot. The new image must call `mark_valid` within
/// 15 s of booting or the bootloader rolls back to the old one.
async fn ota(sock: &mut TcpSocket<'_>, req: &Request, buf: &mut [u8]) -> Result<(), &'static str> {
    let len = req.content_length;
    let mut guard = FLASH.lock().await;
    let flash = guard.as_mut().ok_or("flash busy")?;
    let mut table = [0u8; PARTITION_TABLE_MAX_LEN];
    let mut updater = OtaUpdater::new(flash, &mut table).map_err(|_| "no ota partitions")?;
    {
        let (mut region, slot) = updater.next_partition().map_err(|_| "no next partition")?;
        if len < SECTOR || len > region.partition_size() {
            drop(region);
            return respond(sock, "400 Bad Request", "text/plain", b"bad image size\n").await;
        }
        info!("ota: {len} bytes -> {slot:?}");
        let erase_to = len.div_ceil(SECTOR) * SECTOR;
        with_ui_parked(|| region.erase(0, erase_to as u32)).map_err(|_| "erase")?;
        let mut block = vec![0xffu8; SECTOR];
        let mut fill = 0usize;
        let mut written = 0usize;
        let mut first = true;
        // the part of the body that came in with the headers, then the rest from the socket
        let mut pending: Vec<u8> = buf[req.body_start..req.filled].to_vec();
        while written + fill < len {
            if pending.is_empty() {
                let mut chunk = [0u8; 1024];
                let n = sock.read(&mut chunk).await.map_err(|_| "read body")?;
                if n == 0 {
                    return Err("upload ended early");
                }
                pending.extend_from_slice(&chunk[..n]);
            }
            let take = pending.len().min(SECTOR - fill).min(len - written - fill);
            block[fill..fill + take].copy_from_slice(&pending[..take]);
            pending.drain(..take);
            fill += take;
            if fill == SECTOR || written + fill == len {
                if first && block[0] != 0xE9 {
                    drop(region);
                    return respond(sock, "400 Bad Request", "text/plain", b"not an ESP image\n").await;
                }
                first = false;
                with_ui_parked(|| region.write(written as u32, &block[..fill.div_ceil(4) * 4])).map_err(|_| "flash write")?;
                written += fill;
                fill = 0;
                block.fill(0xff);
            }
        }
    }
    with_ui_parked(|| updater.activate_next_partition()).map_err(|_| "activate")?;
    with_ui_parked(|| updater.set_current_ota_state(OtaImageState::New)).map_err(|_| "ota state")?;
    drop(updater);
    drop(guard);
    respond(sock, "200 OK", "text/plain", b"ok, rebooting\n").await?;
    info!("ota ok, rebooting");
    crate::net::LEAVE.signal(());
    let _ = embassy_time::with_timeout(Duration::from_secs(3), crate::net::LEFT.wait()).await; // deauth reaches the AP first
    esp_hal::system::software_reset()
}

/// Rollback guard: a freshly flashed OTA image is kept only once it has a network address and has run 15 s more, so an image
/// that boots but cannot reach the network (and so could never be replaced over Wi-Fi) rolls back on the next reset.
#[embassy_executor::task]
pub async fn mark_valid_task(stack: Stack<'static>) {
    stack.wait_config_up().await;
    Timer::after(Duration::from_secs(15)).await;
    let mut guard = FLASH.lock().await;
    if let Some(flash) = guard.as_mut() {
        let mut table = [0u8; PARTITION_TABLE_MAX_LEN];
        if let Ok(mut updater) = OtaUpdater::new(flash, &mut table) {
            match with_ui_parked(|| updater.set_current_ota_state(OtaImageState::Valid)) {
                Ok(()) => info!("ota: image marked valid"),
                Err(e) => warn!("ota: could not mark valid: {e:?}"),
            }
        }
    }
}

// ---- saved settings ----

/// The ship filter survives reboots: 8 bytes in the (unused) `phy_init` partition at 0x11000: "FLT1", the mask, and its
/// complement as a check. The C firmware never writes there either.
const SETTINGS_ADDR: u32 = 0x11000;

pub async fn load_filter() -> Option<u16> {
    use embedded_storage::ReadStorage;
    let mut guard = FLASH.lock().await;
    let mut b = [0u8; 8];
    guard.as_mut()?.read(SETTINGS_ADDR, &mut b).ok()?;
    let (mask, check) = (u16::from_le_bytes([b[4], b[5]]), u16::from_le_bytes([b[6], b[7]]));
    (&b[..4] == b"FLT1" && mask == !check).then_some(mask)
}

/// Filter masks to save, sent by the UI (core 1); `filter_save_task` on core 0 writes them.
pub static FILTER_SAVE: embassy_sync::signal::Signal<CriticalSectionRawMutex, u16> = embassy_sync::signal::Signal::new();

#[embassy_executor::task]
pub async fn filter_save_task() {
    loop {
        let mask = FILTER_SAVE.wait().await;
        save_filter(mask).await;
    }
}

async fn save_filter(mask: u16) {
    use embedded_storage::Storage;
    let mut b = [0u8; 8];
    b[..4].copy_from_slice(b"FLT1");
    b[4..6].copy_from_slice(&mask.to_le_bytes());
    b[6..8].copy_from_slice(&(!mask).to_le_bytes());
    let mut guard = FLASH.lock().await;
    if let Some(flash) = guard.as_mut() {
        match with_ui_parked(|| flash.write(SETTINGS_ADDR, &b)) {
            Ok(()) => info!("filter saved: {mask:#x}"),
            Err(e) => warn!("filter save failed: {e:?}"),
        }
    }
}
