//! The client side of websocket framing (RFC 6455), just what the feed needs.
use alloc::{string::String, vec::Vec};

use embedded_io_async::{Read, Write};

pub async fn read_exact<R: Read>(r: &mut R, mut buf: &mut [u8]) -> Result<(), &'static str> {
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
pub async fn send_frame<W: Write>(w: &mut W, opcode: u8, payload: &[u8], key: [u8; 4]) -> Result<(), &'static str> {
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

/// Base64 of exactly 16 bytes (the websocket key), no alloc.
pub fn base64_16(input: &[u8; 16]) -> String {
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
