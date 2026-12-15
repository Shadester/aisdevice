//! Open Waters AIS feed over TLS: a websocket (`/v1/stream`) plus a REST snapshot (`/v1/vessels`) every 10 minutes.
//! Parsing lives in `aiscore::feed`; this file is only the transport.
use alloc::{string::String, vec::Vec};

use aiscore::{feed as parse, region::FEED, ships::ShipTable};
use embassy_net::{dns::DnsQueryType, tcp::TcpSocket, Stack};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, mutex::Mutex};
use embassy_time::{Duration, Instant, Timer};
use embedded_io_async::Write;
use embedded_tls::{webpki::CertVerifier, Aes128GcmSha256, Certificate, InsecureIgnoreDates, TlsConfig, TlsConnection, TlsContext};

use crate::status as stats;
use crate::ws::{base64_16, read_exact, send_frame};
use log::{info, warn};

pub const HOST: &str = "ais.openwaters.io";
/// Shared between the feed tasks and the UI.
pub static SHIPS: Mutex<CriticalSectionRawMutex, Option<ShipTable>> = Mutex::new(None);

/// Set once the first snapshot attempt is over: two TLS handshakes at the same time did not finish on this RAM budget.

use core::sync::atomic::Ordering::Relaxed;

const MSG_MAX: usize = 16 * 1024;
const SNAP_MAX: usize = 192 * 1024; // the SF Bay snapshot is ~90 KB
const SNAP_EVERY: Duration = Duration::from_secs(10 * 60);

pub fn now_us() -> i64 {
    Instant::now().as_micros() as i64
}

fn bbox() -> String {
    alloc::format!("{},{},{},{}", FEED[0], FEED[1], FEED[2], FEED[3])
}

// ---- REST snapshot ----

#[embassy_executor::task]
pub async fn snapshot_task(stack: Stack<'static>) {
    stack.wait_config_up().await;
    loop {
        stats::SNAP_STEP.store(1, Relaxed); // fetching
        // the buffer lives only while fetching and parsing: 10 minutes of idle time would otherwise hold 192 KB of PSRAM
        let mut body = allocator_api2::vec::Vec::with_capacity_in(SNAP_MAX, esp_alloc::ExternalMemory);
        let wait = match fetch_snapshot(stack, &mut body).await {
            Ok(()) => {
                stats::SNAP_STEP.store(2, Relaxed); // parsing
                let json = core::str::from_utf8(&body).unwrap_or("");
                let mut guard = crate::shared::lock(&SHIPS).await;
                let n = parse::load_snapshot(guard.as_mut().unwrap(), json, aiscore::ships::STALE_US / 2, now_us());
                info!("snapshot: {n} vessels ({} KB)", body.len() / 1024);
                stats::SNAP_OK.fetch_add(1, Relaxed);
                stats::SNAP_VESSELS.store(n as u32, Relaxed);
                stats::SNAP_LAST_S.store(stats::stamp(), Relaxed);
                SNAP_EVERY
            }
            Err(e) => {
                // without a snapshot only the ships that happen to broadcast show up: try again soon, not in 10 minutes
                warn!("snapshot failed: {e}, retrying in 20 s");
                stats::SNAP_FAIL.fetch_add(1, Relaxed);
                Duration::from_secs(20)
            }
        };
        info!("heap: {} bytes free, {} used", esp_alloc::HEAP.free(), esp_alloc::HEAP.used());
        drop(body);
        stats::SNAP_STEP.store(3, Relaxed); // sleeping
        Timer::after(wait).await;
    }
}

async fn fetch_snapshot(stack: Stack<'static>, body: &mut allocator_api2::vec::Vec<u8, esp_alloc::ExternalMemory>) -> Result<(), &'static str> {
    open_tls!(stack, tls);
    // HTTP/1.0: the server must then answer without chunked transfer encoding, so the body is everything until close
    let req = alloc::format!("GET /v1/vessels?bbox={}&max_age=10m HTTP/1.0\r\nHost: {HOST}\r\nAccept: application/json\r\n\r\n", bbox());
    tls.write_all(req.as_bytes()).await.map_err(|_| "write")?;
    tls.flush().await.map_err(|_| "flush")?;
    body.clear();
    let mut chunk = crate::mem::psram(4096);
    loop {
        match tls.read(&mut chunk).await {
            Ok(0) | Err(_) => break, // close_notify or reset: end of body
            Ok(n) => {
                if body.len() + n > SNAP_MAX {
                    return Err("snapshot too large");
                }
                body.extend_from_slice(&chunk[..n]);
            }
        }
    }
    let end = body.windows(4).position(|w| w == b"\r\n\r\n").ok_or("no http header")?;
    if !body.starts_with(b"HTTP/1.") || &body[9..12] != b"200" {
        return Err("http status not 200");
    }
    body.drain(..end + 4);
    Ok(())
}

// ---- websocket ----

#[embassy_executor::task]
pub async fn stream_task(stack: Stack<'static>) {
    stack.wait_config_up().await;
    let mut failures = 0u32;
    loop {
        let started = Instant::now();
        stats::WS_STEP.store(1, Relaxed); // connecting
        match stream(stack).await {
            Ok(()) => warn!("feed closed by the server"),
            Err(e) => warn!("feed error: {e}"),
        }
        // Open Waters allows 10 connects a minute: back off 5, 10, 20 .. 60 s, reset after a connection that lasted
        failures = if started.elapsed() > Duration::from_secs(60) { 0 } else { failures + 1 };
        stats::WS_STEP.store(9, Relaxed); // backing off
        Timer::after(Duration::from_secs((5u64 << failures.min(4)).min(60))).await;
    }
}

async fn stream(stack: Stack<'static>) -> Result<(), &'static str> {
    let rng = esp_hal::rng::Rng::new();
    open_tls!(stack, tls);
    let key = b"aisdevice-ws-key"; // Sec-WebSocket-Key: any 16 bytes, base64; the server only echoes a hash
    let b64 = base64_16(key);
    let req = alloc::format!(
        "GET /v1/stream HTTP/1.1\r\nHost: {HOST}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {b64}\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    tls.write_all(req.as_bytes()).await.map_err(|_| "write")?;
    tls.flush().await.map_err(|_| "flush")?;
    // response header: read byte by byte up to the blank line so no frame bytes are swallowed
    let mut head = Vec::new();
    let mut b = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        read_exact(&mut tls, &mut b).await?;
        head.push(b[0]);
        if head.len() > 2048 {
            return Err("http header too long");
        }
    }
    if !head.starts_with(b"HTTP/1.1 101") {
        return Err("websocket upgrade refused");
    }
    let sub = alloc::format!("{{\"type\":\"subscribe\",\"bbox\":[[{}]]}}", bbox());
    send_frame(&mut tls, 1, sub.as_bytes(), rng.random().to_le_bytes()).await?;
    info!("feed connected");
    stats::WS_CONNECTS.fetch_add(1, Relaxed);
    stats::WS_STEP.store(2, Relaxed); // streaming

    let mut msg = allocator_api2::vec::Vec::with_capacity_in(MSG_MAX, esp_alloc::ExternalMemory); // PSRAM, see mem.rs
    let mut payload_buf = crate::mem::psram(MSG_MAX);
    let mut oversized = false;
    loop {
        let mut h = [0u8; 2];
        read_exact(&mut tls, &mut h).await?;
        let (fin, opcode) = (h[0] & 0x80 != 0, h[0] & 0x0f);
        let mut len = (h[1] & 0x7f) as usize;
        if len == 126 {
            let mut e = [0u8; 2];
            read_exact(&mut tls, &mut e).await?;
            len = u16::from_be_bytes(e) as usize;
        } else if len == 127 {
            let mut e = [0u8; 8];
            read_exact(&mut tls, &mut e).await?;
            len = u64::from_be_bytes(e) as usize;
        }
        // server frames are unmasked
        let payload = &mut payload_buf[..if len <= MSG_MAX { len } else { 0 }];
        if len > MSG_MAX {
            let mut sink = [0u8; 512];
            let mut left = len;
            while left > 0 {
                let n = left.min(sink.len());
                read_exact(&mut tls, &mut sink[..n]).await?;
                left -= n;
            }
            oversized = true;
        } else {
            read_exact(&mut tls, payload).await?;
        }
        match opcode {
            0 | 1 | 2 => {
                if opcode == 1 {
                    msg.clear();
                    oversized = len > MSG_MAX;
                }
                if !oversized && msg.len() + payload.len() <= MSG_MAX {
                    msg.extend_from_slice(payload);
                } else {
                    oversized = true;
                }
                stats::WS_EVENTS.fetch_add(1, Relaxed);
                stats::WS_LAST_S.store(stats::stamp(), Relaxed);
                if fin && opcode != 2 && !oversized {
                    if let Ok(text) = core::str::from_utf8(&msg) {
                        let mut guard = crate::shared::lock(&SHIPS).await;
                        match parse::handle_event(guard.as_mut().unwrap(), text, now_us()) {
                            parse::Handled::Other => info!("feed: {}", &text[..text.len().min(120)]),
                            parse::Handled::Bad => warn!("feed: bad json ({} bytes)", text.len()),
                            _ => {}
                        }
                    }
                }
            }
            8 => return Ok(()),
            9 => send_frame(&mut tls, 10, payload, rng.random().to_le_bytes()).await?, // pong echoes the ping payload
            _ => {}
        }
    }
}

