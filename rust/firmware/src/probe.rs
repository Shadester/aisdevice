//! Step-4 probe: DNS, TCP, TLS 1.3 and one HTTPS request to Open Waters, logged. Replaced by the real feed.
use embassy_net::{dns::DnsQueryType, tcp::TcpSocket, Stack};
use embassy_time::Duration;
use embedded_tls::{Aes128GcmSha256, TlsConfig, TlsConnection, TlsContext, UnsecureProvider};
use embedded_tls::{TlsError};
#[allow(non_snake_case)]
use log::{info, warn};
use rand_core::{CryptoRng, RngCore};

/// esp-hal's hardware RNG as a rand_core generator (random while the radio is on).
pub struct HwRng(pub esp_hal::rng::Rng);

impl RngCore for HwRng {
    fn next_u32(&mut self) -> u32 {
        self.0.random()
    }
    fn next_u64(&mut self) -> u64 {
        (u64::from(self.next_u32()) << 32) | u64::from(self.next_u32())
    }
    fn fill_bytes(&mut self, dest: &mut [u8]) {
        for chunk in dest.chunks_mut(4) {
            chunk.copy_from_slice(&self.next_u32().to_le_bytes()[..chunk.len()]);
        }
    }
    fn try_fill_bytes(&mut self, dest: &mut [u8]) -> Result<(), rand_core::Error> {
        self.fill_bytes(dest);
        Ok(())
    }
}
impl CryptoRng for HwRng {}


pub async fn run(stack: Stack<'static>, rng: HwRng) {
    stack.wait_config_up().await;
    if let Some(cfg) = stack.config_v4() {
        info!("ip {}", cfg.address);
    }
    for host in ["example.com", "www.google.com", "ais.openwaters.io"] {
        match request(stack, HwRng(esp_hal::rng::Rng::new()), host).await {
            Ok(()) => info!("probe {host} ok"),
            Err(e) => warn!("probe {host} failed: {e}"),
        }
    }
    let _ = rng;
}

async fn request(stack: Stack<'static>, rng: HwRng, HOST: &str) -> Result<(), &'static str> {
    let addr = *stack.dns_query(HOST, DnsQueryType::A).await.map_err(|_| "dns")?.first().ok_or("dns empty")?;
    info!("{HOST} = {addr}");
    let mut rx = alloc::vec![0u8; 4096];
    let mut tx = alloc::vec![0u8; 2048];
    let mut socket = TcpSocket::new(stack, &mut rx, &mut tx);
    socket.set_timeout(Some(Duration::from_secs(20)));
    socket.connect((addr, 443)).await.map_err(|_| "tcp connect")?;
    info!("tcp connected");
    let mut read_buf = alloc::vec![0u8; 16640];
    let mut write_buf = alloc::vec![0u8; 2048];
    let config = TlsConfig::new().with_server_name(HOST);
    let mut tls = TlsConnection::new(socket, &mut read_buf, &mut write_buf);
    tls.open(TlsContext::new(&config, UnsecureProvider::new::<Aes128GcmSha256>(rng))).await.map_err(|e: TlsError| {
        warn!("tls: {e:?}");
        "tls handshake"
    })?;
    info!("tls up");
    use embedded_io_async::{Read, Write};
    let req = alloc::format!("GET / HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n");
    tls.write_all(req.as_bytes()).await.map_err(|_| "write")?;
    tls.flush().await.map_err(|_| "flush")?;
    let mut buf = [0u8; 512];
    let n = tls.read(&mut buf).await.map_err(|_| "read")?;
    info!("got {n} bytes: {}", core::str::from_utf8(&buf[..n.min(120)]).unwrap_or("?").lines().next().unwrap_or(""));
    Ok(())
}
