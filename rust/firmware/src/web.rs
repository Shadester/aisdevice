//! HTTP server on port 80, same endpoints as the C firmware: `GET /screenshot` (BMP) and `POST /ota`. Every request needs the
//! header `X-Token: <OTA_TOKEN>` (from main/secrets.h). Plain HTTP on the LAN, like the C version.
use alloc::{vec, vec::Vec};

use embassy_net::{tcp::TcpSocket, Stack};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, mutex::Mutex};
use embassy_time::{Duration, Timer};
use embedded_io_async::{Read, Write};
use esp_bootloader_esp_idf::{ota::OtaImageState, ota_updater::OtaUpdater, partitions::PARTITION_TABLE_MAX_LEN};
use esp_storage::FlashStorage;
use log::{info, warn};

const TOKEN: &str = env!("OTA_TOKEN");
const SECTOR: usize = 4096;

/// The frame that is on the display (RGB565), shared with the UI for screenshots.
pub static FRAME: Mutex<CriticalSectionRawMutex, Vec<u16>> = Mutex::new(Vec::new());
pub static FLASH: Mutex<CriticalSectionRawMutex, Option<FlashStorage<'static>>> = Mutex::new(None);
pub const W: usize = 320;
pub const H: usize = 480;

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
    let mut rx = vec![0u8; 4096];
    let mut tx = vec![0u8; 4096];
    let mut buf = vec![0u8; 2048];
    loop {
        let mut sock = TcpSocket::new(stack, &mut rx, &mut tx);
        sock.set_timeout(Some(Duration::from_secs(30)));
        if sock.accept(80).await.is_err() {
            continue;
        }
        if let Err(e) = handle(&mut sock, &mut buf).await {
            warn!("http: {e}");
        }
        sock.close();
        let _ = sock.flush().await;
        sock.abort();
        // let the stack release the socket before reusing the buffers
        Timer::after(Duration::from_millis(20)).await;
    }
}

async fn handle(sock: &mut TcpSocket<'_>, buf: &mut [u8]) -> Result<(), &'static str> {
    let req = read_request(sock, buf).await?;
    if !req.authorized {
        return respond(sock, "401 Unauthorized", "text/plain", b"bad token\n").await;
    }
    let path = req.path.split('?').next().unwrap_or("");
    match (req.method.as_str(), path) {
        ("GET", "/screenshot") => screenshot(sock).await,
        ("POST", "/ota") => ota(sock, &req, buf).await,
        _ => respond(sock, "404 Not Found", "text/plain", b"not found\n").await,
    }
}

fn put32(p: &mut [u8], v: u32) {
    p.copy_from_slice(&v.to_le_bytes());
}

/// The composed frame as a top-down 24-bit BMP.
async fn screenshot(sock: &mut TcpSocket<'_>) -> Result<(), &'static str> {
    let frame = FRAME.lock().await.clone(); // copy, so the UI is not blocked while the bytes go out over Wi-Fi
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
        region.erase(0, erase_to as u32).map_err(|_| "erase")?;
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
                region.write(written as u32, &block[..fill.div_ceil(4) * 4]).map_err(|_| "flash write")?;
                written += fill;
                fill = 0;
                block.fill(0xff);
            }
        }
    }
    updater.activate_next_partition().map_err(|_| "activate")?;
    updater.set_current_ota_state(OtaImageState::New).map_err(|_| "ota state")?;
    drop(updater);
    drop(guard);
    respond(sock, "200 OK", "text/plain", b"ok, rebooting\n").await?;
    info!("ota ok, rebooting");
    Timer::after(Duration::from_millis(500)).await;
    esp_hal::system::software_reset()
}

/// Rollback guard: a freshly flashed OTA image must run 15 s before it is kept. Call once at start-up.
#[embassy_executor::task]
pub async fn mark_valid_task() {
    Timer::after(Duration::from_secs(15)).await;
    let mut guard = FLASH.lock().await;
    if let Some(flash) = guard.as_mut() {
        let mut table = [0u8; PARTITION_TABLE_MAX_LEN];
        if let Ok(mut updater) = OtaUpdater::new(flash, &mut table) {
            match updater.set_current_ota_state(OtaImageState::Valid) {
                Ok(()) => info!("ota: image marked valid"),
                Err(e) => warn!("ota: could not mark valid: {e:?}"),
            }
        }
    }
}
