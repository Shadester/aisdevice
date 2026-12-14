//! Open Waters AIS feed over TLS: a websocket (`/v1/stream`) plus a REST snapshot (`/v1/vessels`) every 10 minutes.
//! Parsing lives in `aiscore::feed`; this file is only the transport.
use alloc::{string::String, vec, vec::Vec};

use aiscore::{feed as parse, region::FEED, ships::ShipTable};
use embassy_net::{dns::DnsQueryType, tcp::TcpSocket, Stack};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, mutex::Mutex, signal::Signal};
use embassy_time::{Duration, Instant, Timer};
use embedded_io_async::{Read, Write};
use embedded_tls::{webpki::CertVerifier, Aes128GcmSha256, Certificate, InsecureIgnoreDates, TlsConfig, TlsConnection, TlsContext};
use log::{info, warn};


pub const HOST: &str = "ais.openwaters.io";
/// Shared between the feed tasks and the UI.
pub static SHIPS: Mutex<CriticalSectionRawMutex, Option<ShipTable>> = Mutex::new(None);

/// Set once the first snapshot attempt is over: two TLS handshakes at the same time did not finish on this RAM budget.
static FIRST_SNAPSHOT_DONE: Signal<CriticalSectionRawMutex, ()> = Signal::new();

/// Health counters for `GET /status`: the serial log is not always readable.
pub mod stats {
    use core::sync::atomic::AtomicU32;
    pub static WS_CONNECTS: AtomicU32 = AtomicU32::new(0);
    pub static WS_EVENTS: AtomicU32 = AtomicU32::new(0);
    /// seconds since boot + 1 of the last event (0 = never); no 64-bit atomics on Xtensa
    pub static WS_LAST_S: AtomicU32 = AtomicU32::new(0);
    /// last thing the websocket task did, as a short code (see `stream_task`)
    pub static WS_STEP: AtomicU32 = AtomicU32::new(0);
    pub static SNAP_OK: AtomicU32 = AtomicU32::new(0);
    pub static SNAP_FAIL: AtomicU32 = AtomicU32::new(0);
    pub static SNAP_LAST_S: AtomicU32 = AtomicU32::new(0);
    pub static SNAP_VESSELS: AtomicU32 = AtomicU32::new(0);
    pub static SNAP_STEP: AtomicU32 = AtomicU32::new(0);
    /// duration of the last TLS handshake incl. certificate verification, ms
    pub static TLS_MS: AtomicU32 = AtomicU32::new(0);
    pub static TLS_FAIL: AtomicU32 = AtomicU32::new(0);
}
use core::sync::atomic::Ordering::Relaxed;

const MSG_MAX: usize = 16 * 1024;
const SNAP_MAX: usize = 320 * 1024;
const SNAP_EVERY: Duration = Duration::from_secs(10 * 60);

pub fn now_us() -> i64 {
    Instant::now().as_micros() as i64
}

/// The only trust anchor: Let's Encrypt's ECDSA root. Open Waters' chain is leaf <- YE1 <- Root YE <- ISRG Root X2.
const ROOT: &[u8] = include_bytes!("../certs/isrg-root-x2.der");

/// DNS + TCP + TLS 1.3 handshake with the server certificate chain and name verified against `ROOT`. Certificate dates are
/// not checked: there is no clock yet (NTP would add one).
macro_rules! open_tls {
    ($stack:expr, $tls:ident) => {
        let addr = *$stack.dns_query(HOST, DnsQueryType::A).await.map_err(|_| "dns")?.first().ok_or("dns empty")?;
        info!("{HOST} = {addr}");
        let mut tcp_rx = crate::mem::psram(4096);
        let mut tcp_tx = crate::mem::psram(2048);
        let mut socket = TcpSocket::new($stack, &mut tcp_rx, &mut tcp_tx);
        socket.set_timeout(Some(Duration::from_secs(60)));
        socket.connect((addr, 443)).await.map_err(|_| "tcp connect")?;
        info!("tcp connected");
        let mut read_buf = crate::mem::psram(16640);
        let mut write_buf = crate::mem::psram(2048);
        let config = TlsConfig::new().with_server_name(HOST);
        let mut $tls = TlsConnection::<_, Aes128GcmSha256>::new(socket, &mut read_buf, &mut write_buf);
        let verifier: CertVerifier<Aes128GcmSha256, InsecureIgnoreDates, 4096> = CertVerifier::new(Certificate::X509(ROOT));
        let t0 = Instant::now();
        $tls.open(TlsContext::new(&config, verifier)).await.map_err(|e| {
            warn!("tls: {e:?}");
            stats::TLS_FAIL.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
            "tls handshake"
        })?;
        info!("tls up, certificate verified ({} ms)", t0.elapsed().as_millis());
        stats::TLS_MS.store(t0.elapsed().as_millis() as u32, core::sync::atomic::Ordering::Relaxed);
    };
}

fn bbox() -> String {
    alloc::format!("{},{},{},{}", FEED[0], FEED[1], FEED[2], FEED[3])
}

// ---- REST snapshot ----

#[embassy_executor::task]
pub async fn snapshot_task(stack: Stack<'static>) {
    stack.wait_config_up().await;
    let mut body = Vec::<u8>::with_capacity(SNAP_MAX);
    let mut wait = SNAP_EVERY;
    loop {
        stats::SNAP_STEP.store(1, Relaxed); // fetching
        match fetch_snapshot(stack, &mut body).await {
            Ok(()) => {
                stats::SNAP_STEP.store(2, Relaxed); // parsing
                wait = SNAP_EVERY;
                let json = core::str::from_utf8(&body).unwrap_or("");
                let mut guard = SHIPS.lock().await;
                let n = parse::load_snapshot(guard.as_mut().unwrap(), json, aiscore::ships::STALE_US / 2, now_us());
                info!("snapshot: {n} vessels ({} KB)", body.len() / 1024);
                stats::SNAP_OK.fetch_add(1, Relaxed);
                stats::SNAP_VESSELS.store(n as u32, Relaxed);
                stats::SNAP_LAST_S.store((now_us() / 1_000_000) as u32 + 1, Relaxed);
            }
            Err(e) => {
                // without a snapshot only the ships that happen to broadcast show up: try again soon, not in 10 minutes
                warn!("snapshot failed: {e}, retrying in 20 s");
                stats::SNAP_FAIL.fetch_add(1, Relaxed);
                wait = Duration::from_secs(20);
            }
        }
        FIRST_SNAPSHOT_DONE.signal(());
        info!("heap: {} bytes free, {} used", esp_alloc::HEAP.free(), esp_alloc::HEAP.used());
        stats::SNAP_STEP.store(3, Relaxed); // sleeping
        Timer::after(wait).await;
    }
}

async fn fetch_snapshot(stack: Stack<'static>, body: &mut Vec<u8>) -> Result<(), &'static str> {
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
    FIRST_SNAPSHOT_DONE.wait().await;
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

async fn read_exact<R: Read>(r: &mut R, mut buf: &mut [u8]) -> Result<(), &'static str> {
    while !buf.is_empty() {
        let n = r.read(buf).await.map_err(|_| "read")?;
        if n == 0 {
            return Err("eof");
        }
        buf = &mut buf[n..];
    }
    Ok(())
}

/// One masked client frame (text, pong, ...). Clients must mask; the key is random per frame.
async fn send_frame<W: Write>(w: &mut W, opcode: u8, payload: &[u8], key: [u8; 4]) -> Result<(), &'static str> {
    let mut frame = Vec::with_capacity(payload.len() + 8);
    frame.push(0x80 | opcode);
    match payload.len() {
        n if n < 126 => frame.push(0x80 | n as u8),
        n => {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(n as u16).to_be_bytes());
        }
    }
    frame.extend_from_slice(&key);
    frame.extend(payload.iter().enumerate().map(|(i, b)| b ^ key[i % 4]));
    w.write_all(&frame).await.map_err(|_| "write")?;
    w.flush().await.map_err(|_| "flush")
}

async fn stream(stack: Stack<'static>) -> Result<(), &'static str> {
    let mut rng = esp_hal::rng::Rng::new();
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
                stats::WS_LAST_S.store((now_us() / 1_000_000) as u32 + 1, Relaxed);
                if fin && opcode != 2 && !oversized {
                    if let Ok(text) = core::str::from_utf8(&msg) {
                        let mut guard = SHIPS.lock().await;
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

/// Base64 of exactly 16 bytes (the websocket key), no alloc.
fn base64_16(input: &[u8; 16]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in input.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}
