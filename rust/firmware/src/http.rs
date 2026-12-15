//! HTTP server on port 80, same endpoints as the C firmware plus `/status`. Every request needs the header
//! `X-Token: <OTA_TOKEN>` (from esp-idf/main/secrets.h). Plain HTTP on the LAN, like the C version.
use alloc::{vec, vec::Vec};

use embassy_net::{tcp::TcpSocket, Stack};
use embassy_time::{Duration, Timer};
use embedded_io_async::Write;
use log::{info, warn};

use crate::shared::{Cmd, DIMS, FILTER_MASK, FRAME, VIEW_JSON};

const TOKEN: &str = env!("OTA_TOKEN");

pub struct Request {
    pub method: heapless::String<8>,
    pub path: heapless::String<64>,
    pub authorized: bool,
    pub content_length: usize,
    /// bytes after the headers that were already read (start of the body)
    pub body_start: usize,
    pub filled: usize,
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

pub async fn respond(sock: &mut TcpSocket<'_>, status: &str, ctype: &str, body: &[u8]) -> Result<(), &'static str> {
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
        ("POST", "/ota") => crate::ota::ota(sock, &req, buf).await,
        ("GET", "/view") => {
            let q = query(&req.path);
            if let (Some(lat), Some(lon), Some(zf)) = (q_f32(q, "lat"), q_f32(q, "lon"), q_f32(q, "zf")) {
                crate::shared::send(Cmd::View(lat, lon, zf)).await;
                Timer::after(Duration::from_millis(400)).await; // let the UI apply it before reading back
            }
            let json = crate::shared::lock(&VIEW_JSON).await.clone();
            respond(sock, "200 OK", "application/json", json.as_bytes()).await
        }
        ("GET", "/status") => {
            let json = crate::status::json().await;
            respond(sock, "200 OK", "application/json", json.as_bytes()).await
        }
        ("GET", "/select") => match q_str(query(&req.path), "mmsi").and_then(|m| m.parse::<u32>().ok()) {
            Some(m) => {
                crate::shared::send(Cmd::Select(m)).await;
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
            crate::shared::send(Cmd::Page(page)).await;
            respond(sock, "200 OK", "text/plain", b"ok\n").await
        }
        ("GET", "/rotate") => {
            let r = match q_str(query(&req.path), "rot") {
                Some("auto") => None,
                Some(v) if matches!(v, "0" | "1" | "2" | "3") => Some(v.parse::<u8>().unwrap_or(0)),
                _ => return respond(sock, "400 Bad Request", "text/plain", b"need ?rot=0|1|2|3|auto\n").await,
            };
            crate::shared::send(Cmd::Rotate(r)).await;
            Timer::after(Duration::from_millis(400)).await;
            respond(sock, "200 OK", "text/plain", b"ok\n").await
        }
        ("GET", "/filter") => {
            let q = query(&req.path);
            if let (Some(cat), Some(on)) = (q_str(q, "cat"), q_str(q, "on")) {
                let cat = if cat == "moving" { None } else { cat.parse().ok() };
                crate::shared::send(Cmd::Filter(cat, on == "1")).await;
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
    let frame: Vec<u16> = crate::shared::lock(&FRAME).await.iter().take(W * H).copied().collect(); // copy, so the UI is not blocked while the bytes go out over Wi-Fi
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

